//! The pane, as that of a source file, and what the pointer does there.
use super::{
    super::{
        boxes,
        follow::Stop,
        keys::{point, stop as stopped},
        pane::{self, GLOW, clicked},
        text::{self, Arrow, Beside, Dot, Value, Zone},
    },
    Page, Shown, keys, nothing, values,
};
use crate::{
    dbg::moment::When,
    re::{decompile::{Kind, Mark, Means}, graph::Way},
    ui::{
        anim,
        app::App,
        commands::{self, Cmd},
        debug::{Typed, edit, over},
        doc::{Action, Doc},
        look::{Look, Phase},
        menus::{self, Menu},
        moment,
        panes::{Hold, Pane, View},
        remark,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{self, Align, Align2, Color32, EventFilter, Id, Key, Layout, Rect, Sense, TextEdit, Ui, UiBuilder, pos2, vec2};
use std::{ops::Range, sync::Arc};

pub fn show(app: &mut App, ui: &mut Ui, id: Id, p: &Pane, actions: &mut Vec<Action>) {
    let doc = &app.docs[app.active];
    let key = (p.id, doc.id);
    let stop = stopped(app, doc);
    let st = &mut app.source.pseudo;
    let mut s = st.shown.remove(&key).unwrap_or_else(|| st.shown.get(&(View::Pseudo.id(), doc.id)).map(Shown::like).unwrap_or_default());
    (st.drawn, st.awake) = (true, true);
    // Beside numbers and margin. In steps, so that it is not made for each point that the pane grows.
    let fit = (ui.available_width() - 90.0) / ui.fonts_mut(|f| f.glyph_width(&mono(12.0), '0'));
    let columns = (fit as u32 / 10 * 10).clamp(70, 100);
    let graph = app.settings.pseudo_graph;
    s.follow(ui.ctx(), doc, p.hold != Hold::Follow, stop, (columns, graph), &st.decompiler.clone(), &mut st.pages);
    if let (Some(stop), Some(m)) = (&stop, &app.debug.told.moment)
        && m.when == When::Now
    {
        s.cells.stopped(stop.stop, ui.input(|i| i.time));
    }
    if st.waiting.is_some() {
        ui.ctx().request_repaint();
    }
    let late = s.late(ui.ctx());
    let whole = ui.max_rect();
    match s.page.clone() {
        Some(page) => {
            find(app, ui, id, &mut s, &page);
            if let Some(why) = s.whole.as_ref().filter(|_| graph).and_then(|w| w.no_boxes()) {
                pane::strip(ui).add(egui::Label::new(egui::RichText::new(format!("Shown as text. {why}")).font(theme::ui(11.5)).color(DIM())).truncate());
            }
            code(app, ui, id, &mut s, &page, stop, actions);
        }
        None => pane::nothing(ui, id, &nothing(&s), actions),
    }
    if late {
        // Still, so that nothing is drawn while one waits.
        let at = pos2(whole.right() - 14.0, whole.top() + 12.0);
        let words = if s.page.is_some() { "" } else { "Working" };
        ui.painter().text(at - vec2(12.0, 0.0), Align2::RIGHT_CENTER, words, theme::ui(11.5), FAINT());
        ui.painter().text(at, Align2::CENTER_CENTER, ph::DOTS_THREE, icon(15.0), LINK());
        ui.interact(Rect::from_center_size(at, vec2(18.0, 18.0)), id.with("late"), Sense::hover()).on_hover_text("The text is being made anew");
    }
    app.source.pseudo.shown.insert(key, s);
}

/// The row to look for words in.
fn find(app: &mut App, ui: &mut Ui, id: Id, s: &mut Shown, page: &Page) {
    let Some(f) = &mut s.find else { return };
    let field = id.with("find");
    let mut row = pane::strip(ui);
    row.spacing_mut().item_spacing.x = 4.0;
    row.label(egui::RichText::new(ph::MAGNIFYING_GLASS).font(icon(12.0)).color(FAINT()));
    let (at, all) = keys::count(page, &f.text, s.eye.caret);
    let said = match (at, all) {
        _ if f.text.is_empty() => String::new(),
        (_, 0) => "none".into(),
        (Some(n), all) => format!("{} of {all}", n + 1),
        (None, all) => all.to_string(),
    };
    let mut close = false;
    let resp = row.with_layout(Layout::right_to_left(Align::Center), |ui| {
        close = icon_button(ui, ph::X, "Close", 20.0).clicked();
        ui.label(egui::RichText::new(said).font(mono(11.0)).color(FAINT()));
        let width = ui.available_width();
        ui.add(TextEdit::singleline(&mut f.text).id(field).font(mono(12.0)).text_color(TEXT()).hint_text("Find in this function").frame(egui::Frame::NONE).align(Align2::LEFT_CENTER).desired_width(width))
    }).inner;
    if std::mem::take(&mut f.focus) {
        resp.request_focus();
    }
    let enter = submitted(ui, &resp);
    let ctx = ui.ctx().clone();
    if enter {
        keys::go_on(app, &ctx, s, page, !ui.input(|i| i.modifiers.shift));
        resp.request_focus();
    } else if resp.changed() {
        // The first one from where one is, which is not left while it still fits.
        s.eye.caret.1 = s.eye.caret.1.saturating_sub(1);
        keys::go_on(app, &ctx, s, page, true);
    }
    if close || resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
        s.find = None;
        ui.memory_mut(|m| m.request_focus(id));
    }
}

/// The parts of the text as the listing colours what they are.
fn color(page: &Page, m: &Mark) -> Color32 {
    let register = REGISTER();
    let word = page.word(m);
    let flows = ["if", "else", "while", "do", "for", "return", "goto", "break", "continue", "switch", "case", "default"];
    match (m.kind, &m.means) {
        (Kind::Keyword, _) if flows.contains(&word) => FLOW(),
        (Kind::Keyword | Kind::Type, _) => mix(FAINT(), DIM(), 0.7),
        (_, Means::Variable(n)) => if page.pseudo.variables[*n as usize].guess { mix(DIM(), register, 0.6) } else { register },
        (Kind::Variable | Kind::Parameter, _) => register,
        (Kind::Function | Kind::Global | Kind::Label, _) => NAME(),
        (Kind::Constant, _) if word.starts_with(['"', '\'']) || word.starts_with("L\"") || word.starts_with("L'") => text::color(crate::re::source::Ink::Quote),
        (Kind::Constant, _) => NUMBER(),
        (Kind::Field, _) => mix(DIM(), TEXT(), 0.82),
        (Kind::Comment, _) => COMMENT(),
        (Kind::Sign, _) => mix(FAINT(), DIM(), 0.7),
    }
}

/// The longest run of parts of a line that one instruction stands for.
fn part(page: &Page, line: u32, va: u64) -> Range<u32> {
    let (mut best, mut now): (Range<u32>, Option<Range<u32>>) = (0..0, None);
    for m in page.on(line) {
        let cols = page.place(m).1;
        now = match now {
            _ if m.at != Some(va) || m.kind == Kind::Comment => None,
            Some(r) => Some(r.start..cols.end),
            None => Some(cols),
        };
        if let Some(r) = now.as_ref().filter(|r| r.len() > best.len()) {
            best = r.clone();
        }
    }
    best
}

/// Letters that a box has room for behind its lines while a program is there, so that no step moves the boxes.
const VALUES: usize = 24;

/// The way that the program is about to go from a branch it stands at.
fn goes(look: &Look, doc: &Doc, page: &Page, va: u64) -> Option<(usize, usize)> {
    let from = page.blocks.iter().position(|b| b.jump == Some(va))?;
    let insn = doc.insn_at(doc.image.as_ref()?.va_to_offset(va)?).filter(|i| i.va == va)?;
    // What is printed holds where the instruction jumps, see `Block::jump`.
    let way = if remark::outcome(&look.on(doc), &insn)? { Way::Taken } else { Way::Falls };
    page.blocks[from].out.iter().find(|o| o.1 == way).map(|o| (from, o.0))
}

fn code(app: &mut App, ui: &mut Ui, id: Id, s: &mut Shown, page: &Arc<Page>, stop: Option<Stop>, actions: &mut Vec<Action>) {
    let i = app.active;
    let doc = &app.docs[i];
    let look = app.debug.look();
    // Where the program stands, if that is in this function.
    let arrow = stop.as_ref().and_then(|stop| {
        let now = stop.frame == 0 && stop.when == When::Now && look.phase == Phase::Stopped;
        Some((page.lines.whole(page.line(stop.va)?), if now { Arrow::Next } else { Arrow::Then }))
    });
    let there = stop.as_ref().and_then(|stop| values::There::new(app, doc, page, stop));
    match arrow.as_ref().zip(stop.as_ref()).zip(there).filter(|_| app.settings.source_values) {
        Some((((lines, _), stop), there)) => {
            let line = lines.start;
            s.cells.found(&format!("{:X}", page.function), (stop.stop, stop.thread, stop.frame, stop.va as u32, 0, line, doc.revision), || there.behind(line));
        }
        None => s.cells.clear_code(),
    }

    let pointed = app.lit().and_then(|r| doc.va(r.start)).and_then(|va| page.line(va)).map(|l| page.lines.whole(l));
    let cursor = doc.va(doc.newest().0);
    let current = cursor.and_then(|va| Some((va, page.lines.whole(page.line(va)?))));
    let points: Vec<(u32, bool, bool)> = doc.points.iter().filter(|p| p.watch.is_none()).filter_map(|p| Some((page.line(doc.va(p.at)?)?, p.on, p.conditional))).collect();
    let same = page.at_caret(s.eye.caret).filter(|m| !matches!(m.means, Means::Nothing | Means::Constant(_) | Means::Type(_)) && s.find.is_none()).map(|m| m.means.clone());
    let words = s.find.as_ref().map(|f| f.text.clone());
    let glow = anim::decay(ui.ctx(), s.cells.since(), GLOW);
    let cells = &s.cells;
    let beside = |_: &mut Ui, lines: Range<u32>| -> Vec<Beside> {
        lines.map(|n| {
            let code = || page.lines.code(n);
            let first = page.lines.whole(n).start == n;
            let there: Vec<_> = points.iter().filter(|p| p.0 == n).collect();
            let ran = if look.moment.is_some() || doc.seen.is_some() { code().filter_map(|r| moment::tint(&look, doc, r.start).ran).reduce(|a, b| a || b) } else { None };
            let mut values = if app.settings.source_values { cells.behind(n, glow) } else { vec![] };
            if let Some(name) = keys::went(doc, page, n, None).and_then(|va| doc.image.as_ref()?.locate(va)) {
                values.insert(0, Value { text: format!("went to {name}"), ..Default::default() });
            }
            Beside {
                dot: (!there.is_empty()).then(|| Dot { count: there.len(), on: there.iter().any(|p| p.1), conditional: there.iter().any(|p| p.2), why: None }),
                code: first && code().next().is_some(),
                arrow: arrow.as_ref().filter(|a| a.0.contains(&n)).map(|a| a.1),
                rest: !first,
                ran,
                lit: pointed.as_ref().is_some_and(|l| l.contains(&n)),
                here: current.as_ref().filter(|c| c.1.contains(&n)).map(|c| part(page, n, c.0)),
                same: match (&words, &same) {
                    (Some(words), _) => keys::found(page, words, n),
                    (None, Some(means)) => page.on(n).iter().filter(|m| m.means == *means).map(|m| page.place(m).1).collect(),
                    _ => vec![],
                },
                idle: vec![],
                colors: page.on(n).iter().map(|m| (page.place(m).1, color(page, m))).collect(),
                values,
            }
        }).collect()
    };
    s.eye.called = Some("Pseudocode");
    let runs = pane::look_stopped(app);
    let boxed = (!page.blocks.is_empty()).then(|| {
        let next = stop.filter(|_| arrow.as_ref().is_some_and(|a| a.1 == Arrow::Next));
        let shows = boxes::Shows {
            text: &page.text,
            blocks: &page.blocks,
            of: egui::util::hash((doc.id, page.function)),
            runs,
            room: if app.settings.source_values && (look.moment.is_some() || app.debug.view().is_some_and(|v| v.alive())) { VALUES } else { 0 },
            goes: next.and_then(|n| goes(&look, doc, page, n.va)),
            next: arrow.as_ref().map(|a| a.0.start),
        };
        boxes::show(ui, id, &shows, &mut s.eye, &mut s.boxed, &beside)
    });
    let (touch, led) = match boxed.flatten() {
        Some((touch, led)) => (touch, led.map(|n| page.lines.whole(n).start)),
        None => (text::show(ui, id, &page.text, &mut s.eye, Some(runs), s.cells.valued().into_iter(), beside), None),
    };
    let resp = &touch.resp;
    let at = touch.at.filter(|_| resp.hovered());
    // The instructions of the part light up in the listing, or those of the whole statement.
    let under = at.filter(|a| a.0 == Zone::Text).and_then(|(_, n, col)| page.mark(n, col));
    let lit = at.filter(|a| a.0 != Zone::Margin).map(|a| page.lines.code(a.1).collect::<Vec<_>>());

    let peeks = s.eye.peek && resp.has_focus();
    let says = if peeks { page.at_caret(s.eye.caret) } else { under }.and_then(|m| {
        let key = (stop.map_or(0, |s| s.stop) << 32 | m.range.start as u64, format!("{:?} {}", stop.map(|s| (s.va, s.frame)), doc.revision));
        s.cells.card(key, || values::card(app, doc, page, there, m))
    });
    if s.edit.is_some() {
        // Nothing covers the text while a name is typed into it.
        s.cells.tip = None;
    } else {
        pane::card(ui, resp, &mut s.cells.tip, says, touch.caret.filter(|_| peeks), actions);
    }

    if let Some(line) = touch.moved {
        s.eye.put((line, 0), false);
        actions.push(Action::Run(Cmd::GoOnHere));
    }
    let double = resp.double_clicked() && matches!(touch.at, Some((Zone::Text, ..)));
    let click = clicked(resp, touch.dragged) && !double;
    let mut to = None;
    if let Some((zone, n, col)) = touch.at.filter(|_| click) {
        if zone == Zone::Margin {
            s.eye.put((n, 0), false);
            actions.push(Action::Run(Cmd::ToggleBreakpoint));
        } else if zone == Zone::Number {
            s.eye.put((n, 0), false);
            actions.push(Action::Run(Cmd::RunToCursor));
        } else if ui.input(|i| i.modifiers.command) {
            s.eye.caret = (n, col.min(page.text.line(n).len() as u32));
            actions.push(Action::Run(Cmd::Follow));
        } else {
            to = page.mark(n, col).and_then(|m| m.at).filter(|va| page.lines.contains(*va)).or_else(|| page.lines.entry(n));
        }
    } else if resp.middle_clicked() && let Some((Zone::Text, n, col)) = touch.at {
        s.eye.put((n, col.min(page.text.line(n).len() as u32)), false);
        actions.push(Action::Run(Cmd::FollowInTab));
    } else if double && page.at_caret(s.eye.caret).is_some_and(|m| matches!(m.means, Means::Variable(_) | Means::Function(_) | Means::Global(_))) {
        s.eye.anchor = None;
        actions.push(Action::Run(Cmd::Rename));
    }
    // A line between two boxes leads to its other end.
    if let Some(n) = led {
        s.eye.go((n, 0), false);
        to = page.lines.entry(n);
    }
    let resp = touch.resp.clone();
    let doc = &mut app.docs[i];
    if let Some(all) = lit {
        doc.lines.pointed = all;
    }
    if let Some(va) = to {
        point(doc, &mut s.place, va);
    }
    if resp.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: s.eye.selection().is_some() || s.eye.peek || s.find.is_some() }));
        let line = s.eye.caret.0;
        keys::keyboard(ui, s, actions);
        super::super::keys::moves(ui, &page.text, &mut s.eye, (!page.blocks.is_empty()).then_some(&s.boxed), actions);
        // The listing goes along, as with a click.
        if s.eye.caret.0 != line && let Some(va) = page.lines.entry(s.eye.caret.0) {
            point(&mut app.docs[i], &mut s.place, va);
        }
    }
    typing(app, ui, id, s, page, touch.spot, actions);

    let (stopped, runs) = (pane::look_stopped(app), app.debug.view().is_some_and(|v| v.alive()));
    let doc = &app.docs[i];
    let picked = pane::menu(ui, &resp, actions, |t| {
        let mut m = Menu::default();
        let leads = page.at_caret(s.eye.caret).and_then(|m| keys::leads(doc, page, s.eye.caret.0, m)).is_some();
        m.go = vec![t.row(Cmd::Follow), t.named(Cmd::FollowInTab, if leads { "Open target in a new tab" } else { "Open in a new tab" }), t.named(Cmd::Xrefs, "Find references"), t.row(Cmd::Definition), t.named(Cmd::Pseudocode, "Show in the disassembly")];
        if runs {
            m.go.push(t.named(Cmd::SamePlace, commands::same_place(doc.live.is_some())));
        }
        m.know = vec![t.named(Cmd::Rename, "Rename…"), t.row(Cmd::AddNote), t.row(Cmd::InterpretAs), t.row(Cmd::Bookmark), t.row(Cmd::Explain), menus::own(ph::INFO, "Show what it holds", "Space", 0)];
        m.stop.push(t.breakpoint(keys::set(doc, page, s.eye.caret.0), true));
        if stopped {
            m.stop.push(t.named(Cmd::RunToCursor, "Run to this line"));
            m.more.push(t.row(Cmd::GoOnHere));
        }
        m.copy.push(t.row(Cmd::Copy));
        m.more.extend([t.row(Cmd::CopyOffset), menus::own(ph::COPY, "Copy the function as C", "", 1)]);
        m
    });
    match picked {
        Some(0) => s.eye.peek = true,
        Some(_) => actions.push(Action::CopyText(keys::copied(s.whole.as_ref().unwrap_or(page)), "Pseudocode copied")),
        None => {}
    }
}

/// The field for another name or type, where the old one stands.
fn typing(app: &mut App, ui: &mut Ui, id: Id, s: &mut Shown, page: &Page, spot: Option<Rect>, actions: &mut Vec<Action>) {
    let Some(e) = &mut s.edit else {
        s.eye.spot = None;
        return;
    };
    // The line comes into view first.
    let Some(spot) = spot else { return };
    let clip = ui.clip_rect();
    let wide = ui.painter().layout_no_wrap(format!("{}  ", e.text), mono(12.0), TEXT()).size().x + 14.0;
    let left = spot.left() - 6.0;
    let rect = Rect::from_min_max(pos2(left, spot.top()), pos2((left + wide.max(spot.width() + 12.0).max(120.0)).min(clip.right() - 4.0).max(left + 60.0), spot.bottom()));
    let doc = &app.docs[app.active];
    let new = keys::typed(doc, page, e);
    let hint = match e.what {
        super::Over::Name(_) => "Another name, such as count, or with a type such as int count",
        super::Over::Type(_) => "Its type and name, such as int count. Nothing takes both back",
        super::Over::Head => "What the function takes and returns, such as int check(char *key)",
    };
    if !std::mem::replace(&mut e.open, true) {
        over(ui, &e.text);
    }
    let mut ui = ui.new_child(UiBuilder::new().max_rect(rect));
    match edit(&mut ui, rect, &mut e.text, 12.0, new.as_ref().err().map(String::as_str), hint) {
        Typed::More => return,
        Typed::Cancel => {}
        Typed::Enter => actions.extend(new.ok()),
    }
    (s.edit, s.eye.spot) = (None, None);
    ui.memory_mut(|m| m.request_focus(id));
}

// ---------------------------------------------------------------- The title

pub fn title(doc: &Doc, s: &Shown) -> String {
    function(doc, s).map_or(String::new(), |name| format!("{name} · written by hexed from the code"))
}

/// The name of the function that is shown.
pub fn function(doc: &Doc, s: &Shown) -> Option<String> {
    let va = s.page.as_ref()?.function;
    Some(doc.image.as_ref().and_then(|i| i.name_at(va)).map_or_else(|| format!("sub_{va:X}"), String::from))
}

pub fn tools(app: &mut App, ui: &mut Ui, rect: Rect, s: &mut Shown) -> f32 {
    let Some(page) = &s.whole else { return rect.right() };
    let mut tools = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::right_to_left(Align::Center)));
    tools.spacing_mut().item_spacing.x = 4.0;
    let on = app.settings.source_values;
    if icon_button(&mut tools, if on { ph::EYE } else { ph::EYE_SLASH }, if on { "Hide values beside the text" } else { "Show values beside the text" }, 26.0).clicked() {
        app.settings.source_values = !on;
    }
    if icon_button(&mut tools, ph::COPY, "Copy the function as C", 26.0).clicked() {
        app.act(&ui.ctx().clone(), Action::CopyText(keys::copied(page), "Pseudocode copied"));
    }
    // Without room the name of the pane comes first, as in the disassembly.
    let name = galley(&tools, View::Pseudo.label(), medium(13.0), Color32::PLACEHOLDER, f32::INFINITY).size().x;
    let graph = app.settings.pseudo_graph;
    if tools.available_width() > name + 96.0 && icon_toggle(&mut tools, ph::GRAPH, if graph { "Show as text  Shift Space" } else { "Show as a graph  Shift Space" }, 26.0, graph).clicked() {
        app.settings.pseudo_graph = !graph;
    }
    tools.min_rect().left()
}
