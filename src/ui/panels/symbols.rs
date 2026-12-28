//! Every name in the file, where each one comes from, and how to correct it.
use super::common::*;
use super::strings;
use crate::{
    core::jobs::{self, Job},
    dbg::{Place, Then, Trigger},
    re::{
        evidence,
        image::{Image, Symbol, SymbolKind, qualified},
        know,
        sym::{DebugState, Source},
    },
    ui::{
        anim,
        app::App,
        commands::{self, Cmd, keys_for},
        debug::{self, Space},
        doc::{Action, Doc},
        learn,
        look::{Look, Phase},
        palette, session,
        settings::Settings,
        panes::{self, View},
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{self, Align2, Context, Id, Key, Modifiers, Popup, Rect, Role, Sense, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use rayon::prelude::*;
use std::sync::{Arc, OnceLock};

pub(super) const ROW: f32 = 38.0;
/// Fewer names than this are filtered on the spot; more go to a job.
const AT_ONCE: usize = 20_000;
/// Best known first, as the filter menu lists them.
const SOURCES: [Source; 5] = [Source::User, Source::Debug, Source::File, Source::Seen, Source::Derived];
/// Seconds between two counts of what ran, however fast more is learned.
pub(super) const CALM: f64 = 0.25;

pub fn show(ui: &mut Ui, doc: &mut Doc, look: &Look, _settings: &mut Settings, actions: &mut Vec<Action>) {
    let Some(img) = doc.image.clone() else {
        if doc.overview.buckets.is_empty() && !doc.is_empty() {
            ui.add_space(4.0);
            note(ui, "Analysing…", FAINT());
        } else {
            empty(ui, ph::FUNCTION, "No symbols", "Symbols come from PE, ELF and Mach-O files. This file is none of those.");
        }
        return;
    };
    debug_info(ui, doc, actions);
    if img.symbols.is_empty() {
        empty(ui, ph::FUNCTION, "No names yet", "This file imports and exports nothing, and its symbol table has been stripped.");
        return;
    }

    let function = function(ui, doc, look);
    if let Some(Ok(f)) = &function
        && ui.memory(|m| m.has_focus(panes::id("symbol-filter")))
        && ui.data(|d| d.get_temp::<usize>(picked_id("symbol-filter"))).is_none()
        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter))
    {
        actions.push(palette::lead(doc, look, f.va));
    }
    let picked = keyboard(ui, "symbol-filter", doc.symbols.shown.len());
    let known = known(ui, doc, look);
    let s = &mut doc.symbols;
    filter(ui, "symbol-filter", &mut s.filter, "Filter by name, library or address");
    ui.add_space(6.0);
    segmented(ui, "kind", &[(0usize, "All"), (1, "Imports"), (2, "Exports"), (3, "Local")], &mut s.kind);
    let ran = ran_filter(ui, look, &known);
    refresh(ui, doc, &img, ran, &known);
    if let Some(Ok(f)) = &function {
        exact(ui, doc, look, f, actions);
    }
    count(ui, doc);

    // Drawn from the image the list was made for, so a newer one never mislabels a row.
    let Some(img) = doc.symbols.image.clone() else { return };
    let s = &doc.symbols;
    if s.shown.is_empty() {
        if matches!(function, Some(Ok(_))) {
            return;
        }
        let what = ["symbols", "imports", "exports", "local symbols"][s.kind];
        if s.job.is_none() {
            if ran != Ran::Any && s.filter.trim().is_empty() {
                let (title, body) = match ran {
                    Ran::New => ("Nothing new yet", "Functions that run for the first time in this round appear here."),
                    Ran::NotYet => ("Everything here has run", ""),
                    _ => ("None of these has run", ""),
                };
                empty(ui, ph::FUNNEL_SIMPLE, title, body);
            } else if s.filter.trim().is_empty() {
                empty(ui, ph::FUNCTION, &format!("No {what}"), "");
            } else {
                let why = function.and_then(Result::err).map(|e| e + ".");
                empty(ui, ph::FUNNEL_SIMPLE, "Nothing matches", &why.unwrap_or_else(|| format!("No {what} contain “{}”.", s.filter.trim())));
            }
        }
        return;
    }
    let here = img.offset_to_va(doc.view.cursor);
    let shown = std::mem::take(&mut doc.symbols.shown);
    let tag = egui::util::hash((&doc.symbols.filter, doc.symbols.kind, doc.symbols.source.map(|s| s as u8), ran as u8));
    rows(ui, ROW, shown.len(), tag, picked.at, |ui, i| {
        let y = &img.symbols[shown[i] as usize];
        symbol(ui, doc, look, &img, y, (here == Some(y.va) && y.va != 0, picked.at == Some(i)), actions);
        if picked.at == Some(i) {
            if picked.go {
                actions.push(visit(&img, y));
            }
            if picked.rename && y.va != 0 {
                actions.push(Action::AskName(y.va));
            }
        }
    });
    doc.symbols.shown = shown;
}

// ------------------------------------------------------ Where names come from

/// What is known about debug information, and the next step if it is not loaded.
fn debug_info(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    if let Some(job) = &doc.download {
        let done = job.token.progress();
        let name = doc.missing_pdb().map_or("symbols", |i| &i.name);
        line(ui, &format!("Downloading {name}…"), DIM(), done.map(|p| format!("{:.0}%", p * 100.0)));
        ui.add_space(10.0);
        activity(ui, Some(done));
        ui.add_space(12.0);
        return;
    }
    // Set when the first round of names arrives.
    if doc.know.image.is_none() {
        line(ui, "Looking for debug info…", FAINT(), None);
        ui.add_space(24.0);
        return;
    }
    let know = doc.know.clone();
    match &know.debug {
        DebugState::None => {
            line(ui, "This file names no debug info", DIM(), None);
            steps(ui, false, "Choose file", actions);
        }
        DebugState::Missing(id) => {
            line(ui, &format!("{} is not on this computer", id.name), DIM(), None).on_hover_text(format!("Built as {}\nID {}", id.path, id.key));
            steps(ui, true, "Choose file", actions);
        }
        DebugState::Failed { id, why } => {
            line(ui, &format!("{} could not be used", id.as_ref().map_or("The debug info", |i| &i.name)), WARN(), None);
            note(ui, &capital(why), DIM());
            steps(ui, id.is_some(), "Choose another file", actions);
        }
        DebugState::Loaded { from, names, types, .. } => {
            let file = from.file_name().map_or(from.display().to_string(), |n| n.to_string_lossy().into_owned());
            line(ui, &file, TEXT(), None).on_hover_text(format!("Read from {}", from.display()));
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
            let mut right = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(PAD, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
            if link(&mut right, "Change", false).on_hover_text("Choose another PDB").clicked() {
                actions.push(Action::Run(Cmd::LoadSymbols));
            }
            let edge = right.min_rect().left();
            let mut text = plural(*names as u64, "name", "names");
            if *types > 0 {
                text += &format!(" and {}", plural(*types as u64, "type", "types"));
            }
            text_at(ui, pos2(rect.left() + PAD, rect.center().y), &text, theme::ui(11.5), FAINT(), edge - rect.left() - PAD - 10.0);
            if let Some(w) = &know.warning {
                note(ui, w, theme::WARN());
            }
        }
    }
    ui.add_space(8.0);
}

fn line(ui: &mut Ui, text: &str, color: egui::Color32, right: Option<String>) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let y = rect.center().y;
    let edge = right.map_or(rect.right() - PAD, |t| text_right(ui, pos2(rect.right() - PAD, y), &t, mono(11.0), FAINT()) - 8.0);
    text_at(ui, pos2(rect.left() + PAD, y), text, medium(12.5), color, edge - rect.left() - PAD);
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    resp
}

fn steps(ui: &mut Ui, download: bool, choose: &str, actions: &mut Vec<Action>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(PAD, 0.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.spacing_mut().item_spacing.x = 16.0;
    if download && link(&mut child, "Download", true).on_hover_text("From the symbol server, after asking").clicked() {
        actions.push(Action::Run(Cmd::DownloadSymbols));
    }
    if link(&mut child, choose, false).on_hover_text("Load names and types from a PDB").clicked() {
        actions.push(Action::Run(Cmd::LoadSymbols));
    }
}

// ------------------------------------------------------------------ The list

/// Which names pass the filter: by address, those that only repeat their address last.
/// What `library!function` in the filter leads to while a program runs. The list has only names of this file, or those
/// that lie where they are called so.
fn function(ui: &Ui, doc: &Doc, look: &Look) -> Option<Result<session::Function, String>> {
    let text = &doc.symbols.filter;
    qualified(text)?;
    // Names are looked up among all there are, which is too much for every frame.
    let of = (text.clone(), doc.id, doc.revision, look.now.map(|v| (v.pid, v.stop, v.modules.len())), look.moment.is_some());
    let id = Id::unique("symbol-function");
    type Of = (String, u64, u64, Option<(u32, u64, usize)>, bool);
    let kept: Option<(Of, Option<Result<session::Function, String>>)> = ui.data(|d| d.get_temp(id));
    if let Some((k, f)) = kept && k == of {
        return f;
    }
    // Without a program it is in the list, if anywhere.
    let f = session::function(doc, look, text).filter(|f| f.is_err() || !look.on(doc).modules.is_empty());
    ui.data_mut(|d| d.insert_temp(id, (of, f.clone())));
    f
}

/// The row for it, above all others.
fn exact(ui: &mut Ui, doc: &Doc, look: &Look, f: &session::Function, actions: &mut Vec<Action>) {
    let text = doc.symbols.filter.trim();
    ui.add_space(6.0);
    let (rect, resp) = named_row(ui, ROW, false, &format!("Go to {text}"));
    let (l, r) = (rect.left() + PAD, rect.right() - PAD);
    text_at(ui, pos2(l, rect.top() + 12.0), text, mono(12.0), TEXT(), r - l);
    let b = rect.top() + 27.0;
    ui.painter().text(pos2(l, b), Align2::LEFT_CENTER, ph::ARROW_BEND_DOWN_RIGHT, icon(10.5), LINK());
    let about = f.really.as_ref().map_or("in the running program".into(), |to| format!("leads to {to}"));
    text_at(ui, pos2(l + 15.0, b), &about, theme::ui(11.0), DIM(), r - l - 15.0);
    if resp.clicked() {
        actions.push(palette::lead(doc, look, f.va));
    }
}

fn select(img: &Image, own: &str, filter: &str, kind: Option<SymbolKind>, source: Option<Source>, only: Option<&[u64]>, token: &jobs::Token) -> Vec<u32> {
    let q = filter.trim().to_ascii_lowercase();
    // Something that reads as an address also finds what is at that address.
    let va = (q.len() >= 4).then(|| u64::from_str_radix(q.trim_start_matches("0x"), 16).ok()).flatten();
    let part = qualified(&q);
    let hit = |i: &u32| {
        let y = &img.symbols[*i as usize];
        kind.is_none_or(|k| k == y.kind)
            && source.is_none_or(|s| s == y.source)
            && only.is_none_or(|o| o.binary_search(&y.va).is_ok())
            && (q.is_empty() || contains(&y.name, &q) || contains(&y.detail, &q) || y.raw.as_ref().is_some_and(|r| contains(r, &q)) || part.is_some_and(|(library, name)| contains(&y.name, name) && img.within(y, own, library)) || (va == Some(y.va) && y.va != 0))
            && !token.cancelled()
    };
    let (mut named, rest): (Vec<u32>, Vec<u32>) = (0..img.symbols.len() as u32).into_par_iter().filter(hit).partition(|&i| {
        let y = &img.symbols[i as usize];
        y.source != Source::Derived || !(y.name.starts_with("sub_") || y.name.starts_with("j_sub_"))
    });
    named.extend(rest);
    named
}

/// The image with a row for each of these functions, as most of a stripped file has no name.
fn with_nameless(img: &Arc<Image>, functions: &[u64]) -> Arc<Image> {
    let nameless = functions.iter().filter(|va| know::symbol_at(img, **va).is_none());
    let name = |va: u64| img.name_at(va).map_or_else(|| format!("sub_{va:X}"), str::to_string);
    let rows: Vec<Symbol> = nameless.map(|&va| Symbol { name: name(va), va, source: Source::Derived, ..Default::default() }).collect();
    if rows.is_empty() { img.clone() } else { Arc::new(img.with_symbols(rows)) }
}

fn tally(img: &Image) -> [usize; 5] {
    let add = |mut a: [usize; 5], b: [usize; 5]| {
        a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
        a
    };
    let one = |mut n: [usize; 5], y: &Symbol| {
        n[y.source as usize] += 1;
        n
    };
    img.symbols.par_iter().fold(|| [0; 5], one).reduce(|| [0; 5], add)
}

fn refresh(ui: &Ui, doc: &mut Doc, img: &Arc<Image>, ran: Ran, known: &Arc<Known>) {
    let s = &mut doc.symbols;
    // What ran belongs to the filter as well, and changes on its own.
    let of = (ran != Ran::Any).then(|| (ran, known.clone()));
    let last = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<Option<(Ran, Arc<Known>)>>(Id::unique(("symbol-ran-shown", doc.id))), of.clone()));
    let same = match (&of, &last) {
        (Some(a), Some(b)) => a.0 == b.0 && (Arc::ptr_eq(&a.1, &b.1) || a.1 == b.1),
        (a, b) => a.is_none() && b.is_none(),
    };
    if !same {
        s.shown_for = None;
    }
    let key = (s.filter.clone(), s.kind, s.source, doc.revision);
    if s.shown_for.as_ref() != Some(&key) {
        s.shown_for = Some(key);
        let kind = [None, Some(SymbolKind::Import), Some(SymbolKind::Export), Some(SymbolKind::Symbol)][s.kind];
        let (img, own, q, source, known) = (img.clone(), doc.name.clone(), s.filter.clone(), s.source, known.clone());
        let work = move |t: &jobs::Token| {
            let n = tally(&img);
            let only = known.only(ran);
            let img = only.map_or(img.clone(), |o| with_nameless(&img, o));
            let v = select(&img, &own, &q, kind, source, only, t);
            (img, v, n)
        };
        if doc.image.as_ref().is_some_and(|i| i.symbols.len() < AT_ONCE) {
            let (img, v, n) = work(&jobs::Token::default());
            (s.image, s.shown, s.sources, s.job) = (Some(img), v, n, None);
        } else {
            s.job = Some(Job::spawn(Doc::wake(ui.ctx()), work));
        }
    }
    if let Some((img, v, n)) = jobs::take(&mut s.job) {
        (s.image, s.shown, s.sources) = (Some(img), v, n);
    }
    // The source being filtered by may have gone away.
    if s.source.is_some_and(|x| s.sources[x as usize] == 0) && s.job.is_none() {
        s.source = None;
        ui.ctx().request_repaint();
    }
}

fn count(ui: &mut Ui, doc: &mut Doc) {
    let s = &mut doc.symbols;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let text = plural(s.shown.len() as u64, "name", "names");
    text_at(ui, pos2(rect.left() + PAD, rect.center().y), &text, theme::ui(12.0), FAINT(), 140.0);
    if s.sources.iter().filter(|n| **n > 0).count() < 2 {
        return;
    }
    let mut right = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(PAD, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
    right.spacing_mut().item_spacing.x = 5.0;
    let (c, _) = right.allocate_exact_size(vec2(9.0, 20.0), Sense::hover());
    ui.painter().text(c.center(), Align2::CENTER_CENTER, ph::CARET_DOWN, icon(10.0), FAINT());
    let open = link(&mut right, s.source.map_or("All sources", Source::label), s.source.is_some()).on_hover_text("Show only names from one source");
    let menu = Popup::menu(&open);
    panes::zoom::steady(ui.ctx(), || menu.show(|ui| {
        ui.set_width(200.0);
        ui.spacing_mut().item_spacing.y = 0.0;
        let total = s.sources.iter().sum::<usize>();
        for (choice, label, n) in std::iter::once((None, "All sources", total)).chain(SOURCES.map(|x| (Some(x), x.label(), s.sources[x as usize]))) {
            if n > 0 && menu_item(ui, if s.source == choice { ph::CHECK } else { "" }, label, &commas(n as u64)) {
                s.source = choice;
            }
        }
    }));
}

// ------------------------------------------------------------------- What ran

/// Which functions to list, by whether they ran.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub(super) enum Ran {
    #[default]
    Any,
    Ran,
    New,
    NotYet,
}

/// More functions than this that were watched are looked at in the background.
const WATCHED: usize = 5_000;

/// The count of a document that is shown, what it was made from, and the one being made.
#[derive(Clone, Default)]
struct Kept {
    of: Option<([u64; 4], bool)>,
    known: Arc<Known>,
    at: f64,
    next: Option<(([u64; 4], bool), Arc<OnceLock<Arc<Known>>>)>,
}

/// Functions of a document by address, sorted.
#[derive(Default, PartialEq)]
struct Known {
    ran: Vec<u64>,
    new: Vec<u64>,
    not_yet: Vec<u64>,
    /// Something had been changed in one of the rounds.
    changed: bool,
}

impl Known {
    fn only(&self, ran: Ran) -> Option<&[u64]> {
        match ran {
            Ran::Any => None,
            Ran::Ran => Some(&self.ran),
            Ran::New => Some(&self.new),
            Ran::NotYet => Some(&self.not_yet),
        }
    }
}

fn ran_id() -> Id {
    Id::unique("symbol-ran")
}
fn unchanged_id() -> Id {
    Id::unique("symbol-ran-unchanged")
}

/// List what runs for the first time in the round under way, for when that is about to be named.
pub fn show_new(ctx: &Context) {
    ctx.data_mut(|d| d.insert_temp(ran_id(), Ran::New));
}

/// What is known about the functions of a document having run. Counted again when more was seen.
fn known(ui: &Ui, doc: &Doc, look: &Look) -> Arc<Known> {
    let modules = look.now.map_or(&[][..], |v| &v.modules);
    let version = learn::builds(doc, modules).filter_map(|(b, _)| look.store.get(b)).map(|s| s.version + 1).sum();
    if version == 0 {
        return Default::default();
    }
    let (id, now) = (Id::unique(("symbol-known", doc.id)), ui.input(|i| i.time));
    let unchanged: bool = ui.data(|d| d.get_temp(unchanged_id())).unwrap_or_default();
    let key = ([version, doc.revision, doc.buffer.generation, look.learn.round as u64], unchanged);
    let mut kept: Kept = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let ready = kept.next.as_ref().and_then(|(of, k)| Some((*of, k.get()?.clone())));
    if let Some((of, known)) = ready {
        (kept.of, kept.known, kept.next) = (Some(of), known, None);
    }
    if kept.of != Some(key) && kept.next.is_none() {
        let wait = kept.at + CALM - now;
        // Only more of the same can wait.
        if wait > 0.0 && kept.of.is_some_and(|of| of.1 == unchanged && of.0[1..] == key.0[1..]) {
            ui.ctx().request_repaint_after_secs(wait as f32);
        } else if let Some(image) = doc.image.clone() {
            kept.at = now;
            let seen = || learn::builds(doc, modules).filter_map(|(b, base)| Some((look.store.get(b)?, b, base)));
            let changed = seen().any(|(s, ..)| s.rounds.iter().any(|r| r.changed));
            let few = seen().map(|(s, ..)| s.marks.len()).sum::<usize>() < WATCHED;
            let files: Vec<_> = seen().filter_map(|(_, b, base)| Some((look.store.functions(b, look.learn.round, !unchanged)?, base))).collect();
            let snap = doc.buffer.snapshot();
            let count = move || {
                let mut k = Known { changed, ..Default::default() };
                for (functions, base) in files {
                    let f = functions(base, &|rva, out| evidence::bytes(&image, &snap, base.wrapping_add(rva), out));
                    for (to, from) in [(&mut k.ran, f.ran), (&mut k.new, f.new), (&mut k.not_yet, f.idle)] {
                        to.extend(from.into_iter().map(|rva| base.wrapping_add(rva as u64)));
                    }
                }
                [&mut k.ran, &mut k.new, &mut k.not_yet].into_iter().for_each(|v| v.sort_unstable());
                Arc::new(k)
            };
            if few {
                (kept.of, kept.known) = (Some(key), count());
            } else {
                let (out, wake) = (Arc::new(OnceLock::new()), Doc::wake(ui.ctx()));
                kept.next = Some((key, out.clone()));
                std::thread::spawn(move || {
                    _ = out.set(count());
                    wake();
                });
            }
        }
    }
    let known = kept.known.clone();
    ui.data_mut(|d| d.insert_temp(id, kept));
    known
}

/// One chip for each thing that is known about functions having run, and which one is on. Nothing
/// where nothing is known.
fn ran_filter(ui: &mut Ui, look: &Look, known: &Known) -> Ran {
    let chosen: Ran = ui.data(|d| d.get_temp(ran_id())).unwrap_or_default();
    // A round that has just begun is worth waiting for, though nothing has run in it.
    let waiting = look.learn.on && look.learn.round > 0 && !matches!(look.phase, Phase::None | Phase::Ended);
    name_round(ui, look);
    let all = [
        (Ran::Ran, "Ran", &known.ran, "Functions that were seen to run".to_string()),
        (Ran::New, "New in this round", &known.new, format!("Ran for the first time in “{}”", look.learn.name)),
        (Ran::NotYet, "Not seen yet", &known.not_yet, "Watched for a whole round, and did not run in any".into()),
    ];
    let there = |r: Ran, v: &[u64]| !v.is_empty() || r == Ran::New && waiting;
    let mut next = if all.iter().any(|a| a.0 == chosen && there(a.0, a.2)) { chosen } else { Ran::Any };
    if !all.iter().any(|a| there(a.0, a.2)) && !known.changed {
        return next;
    }
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
        for (r, label, v, tip) in all {
            if there(r, v) && chip(ui, &format!("{label} {}", commas(v.len() as u64)), next == r, &tip).clicked() {
                next = if next == r { Ran::Any } else { r };
                ui.data_mut(|d| d.insert_temp(ran_id(), next));
            }
        }
        if known.changed || ui.data(|d| d.get_temp(unchanged_id())) == Some(true) {
            let on = ui.data(|d| d.get_temp(unchanged_id())).unwrap_or(false);
            if chip(ui, "Without your changes", on, "Leave out rounds in which something in the program had been changed").clicked() {
                ui.data_mut(|d| d.insert_temp(unchanged_id(), !on));
            }
        }
    });
    next
}

/// The field for the name of a round, from “New round…” until Enter or a click elsewhere.
fn name_round(ui: &mut Ui, look: &Look) {
    let Some(mut name) = learn::naming(ui.ctx(), look.learn.round) else { return };
    let id = panes::id("round-name");
    ui.add_space(8.0);
    let r = field(ui, id, &mut name.text, &format!("Name this round, now “{}”", look.learn.name), ph::ARROWS_CLOCKWISE, false, false);
    if !name.open {
        name.open = true;
        ui.memory_mut(|m| m.request_focus(id));
    } else if r.lost_focus() || !ui.memory(|m| m.has_focus(id)) {
        return learn::set_naming(ui.ctx(), None);
    }
    learn::set_naming(ui.ctx(), Some(name));
    if r.changed() {
        ui.ctx().request_repaint();
    }
}

// --------------------------------------------------------------- Stopping there

/// What stopping at a row means: where, on what, and what the menu calls it.
pub(super) type Stop = (Place, Trigger, &'static str);

/// Where a name stops the program: a function when it runs, data that can change when it is written,
/// other data when it is read, and an import at the function itself, whoever calls it.
fn stop_at(doc: &Doc, look: &Look, img: &Image, y: &Symbol) -> Option<Stop> {
    if y.kind == SymbolKind::Import && !y.detail.is_empty() {
        // Those loaded late say so after the name of the library.
        let library = y.detail.split(" (").next().unwrap_or(&y.detail).to_lowercase();
        // Its own name, not the readable form or what the user calls it.
        let name = y.raw.as_deref().unwrap_or(&y.name).to_string();
        return in_program(doc).then(|| (Place::Export(library, name), Trigger::Execute, "Stop when it is called"));
    }
    let s = img.section_of(y.va).filter(|_| y.va != 0)?;
    if s.exec {
        return Some((place(doc, look, y.va)?, Trigger::Execute, "Stop when it runs"));
    }
    let len = if y.size > 0 { y.size } else { img.arch.ptr_size() as u32 };
    Some((place(doc, look, y.va)?, Trigger::Touch { write: s.write, len }, if s.write { "Stop when it is written" } else { "Stop when it is read" }))
}

/// Whether a document is of the kind that hexed can debug.
fn in_program(doc: &Doc) -> bool {
    doc.live.is_some() || doc.image.as_ref().is_some_and(|i| i.build.is_some())
}

pub(super) fn place(doc: &Doc, look: &Look, va: u64) -> Option<Place> {
    let space = Space::of(doc, doc.live.as_ref().map(|_| doc.id)).filter(|_| in_program(doc))?;
    debug::place(space, va, look.now.filter(|v| v.alive()).map(|v| &**v))
}

/// The entries of a row's menu that stop the program there. A row that has one already is marked in
/// the grid, where F9 takes it away.
pub(super) fn stop_menu(ui: &mut Ui, stop: Option<Stop>, actions: &mut Vec<Action>) {
    let Some((place, trigger, label)) = stop else { return };
    for (icon, label, then) in [(ph::RECORD, label, Then::Stop), (ph::LIST_BULLETS, "Log it without stopping", Then::Log)] {
        if menu_item(ui, icon, label, &if then == Then::Stop { keys_for(Cmd::ToggleBreakpoint) } else { String::new() }) {
            actions.push(Action::Stop { places: vec![(place.clone(), trigger)], then });
        }
    }
}

/// A command given while a row was chosen with the arrow keys. `false` leaves it to its owner, which
/// takes it for the place of the cursor.
pub fn does(app: &mut App, ctx: &Context, view: View, cmd: Cmd) -> bool {
    let then = match cmd {
        Cmd::ToggleBreakpoint | Cmd::Xrefs => Then::Stop,
        Cmd::LogHere => Then::Log,
        // Which of these are about the row is said below.
        Cmd::RunToCursor | Cmd::Bookmark | Cmd::CopyOffset | Cmd::InterpretAs | Cmd::Pseudocode => Then::Stop,
        _ => return false,
    };
    let filter = match view {
        View::Symbols => "symbol-filter",
        View::Strings => "string-filter",
        _ => return false,
    };
    let Some(row) = ctx.data(|d| d.get_temp::<usize>(picked_id(filter))) else { return false };
    let Some(d) = app.docs.get(app.active) else { return false };
    if !matches!(cmd, Cmd::ToggleBreakpoint | Cmd::LogHere | Cmd::Xrefs) {
        let at = if view == View::Strings {
            d.strings.shown.get(row).and_then(|i| Some(d.strings.hits.get(*i as usize)?.offset))
        } else {
            let img = d.symbols.image.as_ref();
            img.and_then(|img| img.va_to_offset(img.symbols.get(*d.symbols.shown.get(row)? as usize)?.va))
        };
        let Some(at) = at else { return false };
        if matches!(cmd, Cmd::Pseudocode | Cmd::InterpretAs) {
            // One goes on there.
            app.act(ctx, Action::Goto(at));
            app.act(ctx, Action::Run(cmd));
        } else {
            app.run_at(ctx, at, cmd);
        }
        return true;
    }
    if cmd == Cmd::Xrefs {
        let va = if view == View::Strings {
            d.strings.shown.get(row).and_then(|i| d.va(d.strings.hits.get(*i as usize)?.offset))
        } else {
            d.symbols.shown.get(row).and_then(|i| Some(d.symbols.image.as_ref()?.symbols.get(*i as usize)?.va)).filter(|va| *va != 0)
        };
        let Some(va) = va else { return false };
        app.act(ctx, Action::FindRefs(va));
        return true;
    }
    let look = app.debug.look();
    let stop = if view == View::Strings {
        strings::stop_at(d, &look, row)
    } else {
        let img = d.symbols.image.as_ref();
        img.and_then(|img| stop_at(d, &look, img, img.symbols.get(*d.symbols.shown.get(row)? as usize)?))
    };
    let Some((place, trigger, _)) = stop else {
        app.no_place(ctx);
        return true;
    };
    if then == Then::Log || !crate::ui::session::unset(app, &place, trigger) {
        app.act(ctx, Action::Stop { places: vec![(place, trigger)], then });
    }
    true
}

fn picked_id(filter: &'static str) -> Id {
    panes::id((filter, "picked"))
}

#[derive(Clone, Copy, Default)]
pub(super) struct Picked {
    pub at: Option<usize>,
    pub go: bool,
    pub rename: bool,
}

/// Arrows, Enter and the key for renaming work on the list while its filter has the keyboard.
pub(super) fn keyboard(ui: &Ui, filter: &'static str, n: usize) -> Picked {
    let id = picked_id(filter);
    let field = panes::id(filter);
    if !ui.memory(|m| m.has_focus(field)) {
        // A question about the row comes back to it.
        if ui.memory(|m| m.top_modal_layer().is_none() && m.focused().is_some()) {
            ui.data_mut(|d| d.remove::<usize>(id));
        }
        return Picked::default();
    }
    let mut at: Option<usize> = ui.data(|d| d.get_temp(id));
    let key = |k| ui.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, k)) as isize;
    let page = 12;
    let step = key(Key::ArrowDown) - key(Key::ArrowUp) + page * (key(Key::PageDown) - key(Key::PageUp));
    let rename = commands::shortcut_for(Cmd::Rename).is_some_and(|k| ui.input_mut(|i| i.consume_shortcut(&k)));
    let go = key(Key::Enter) + ui.input_mut(|i| i.count_and_consume_key(Modifiers::COMMAND, Key::Enter)) as isize > 0;
    if n == 0 {
        at = None;
    } else if step != 0 || (go && at.is_none()) {
        let from = at.map_or(-1, |a| a as isize);
        at = Some((from + step.max(if at.is_none() { 1 } else { step })).clamp(0, n as isize - 1) as usize);
    }
    at = at.map(|a| a.min(n.saturating_sub(1)));
    ui.data_mut(|d| match at {
        Some(a) => _ = d.insert_temp(id, a),
        None => _ = d.remove::<usize>(id),
    });
    Picked { at, go, rename }
}

/// What is known about a function having run.
fn said(doc: &Doc, look: &Look, va: u64) -> Option<String> {
    let ev = look.on(doc);
    match ev.code(va).map(|c| c.1).filter(|c| c.hits > 0) {
        Some(c) => Some(format!("Seen {}{}", plural(c.hits as u64, "time", "times"), if c.at_least { " or more" } else { "" })),
        None => ev.ran(va).map(|ran| if ran { "Ran" } else { "Not seen yet" }.into()),
    }
}

fn visit(img: &Image, y: &Symbol) -> Action {
    match img.va_to_offset(y.va).filter(|_| y.va != 0) {
        Some(o) => Action::Goto(o),
        None if y.va == 0 => Action::Toast(format!("{} is forwarded to {}", y.name, y.detail)),
        None => Action::Toast(format!("{} lives at {:X}, which has no bytes in the file", y.name, y.va)),
    }
}

/// A name with its menu, here and in Marks.
pub(super) fn symbol(ui: &mut Ui, doc: &mut Doc, look: &Look, img: &Image, y: &Symbol, (here, picked): (bool, bool), actions: &mut Vec<Action>) {
    let (rect, resp) = named_row(ui, ROW, here, &y.name);
    if picked && !here {
        ui.painter().rect_filled(rect, 6.0, HOVER());
    }
    if picked {
        ui.painter().rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 9.0), vec2(2.0, ROW - 18.0)), 1.0, LINK());
    }
    let (l, r) = (rect.left() + PAD, rect.right() - PAD);
    // What hexed worked out is a little quieter than what the file states.
    let color = if matches!(y.source, Source::Derived | Source::Seen) { mix(DIM(), TEXT(), 0.25) } else { TEXT() };
    text_at(ui, pos2(l, rect.top() + 12.0), &y.name, mono(12.0), color, r - l);
    let glyph = match (y.source, y.kind) {
        (Source::User, _) => ph::PENCIL_SIMPLE,
        (_, SymbolKind::Import) => ph::ARROW_DOWN_LEFT,
        (_, SymbolKind::Export) => ph::ARROW_UP_RIGHT,
        (Source::Derived, _) => ph::LIGHTBULB,
        (Source::Seen, _) => ph::EYE,
        _ => ph::CIRCLE,
    };
    let b = rect.top() + 27.0;
    ui.painter().text(pos2(l, b), Align2::LEFT_CENTER, glyph, icon(10.5), if y.source == Source::User { YOURS() } else { FAINT() });
    let addr = if y.va == 0 { "forwarded".into() } else { format!("{:X}", y.va) };
    let x = text_at(ui, pos2(l + 15.0, b), &addr, mono(11.0), FAINT(), 120.0);
    let g = galley(ui, &y.detail, theme::ui(11.0), FAINT(), r - x - 12.0);
    ui.painter().galley(pos2(r - g.size().x, b - g.size().y / 2.0), g, FAINT());

    if let Some(o) = img.va_to_offset(y.va).filter(|_| y.va != 0) {
        span(&resp, o..o + (y.size as u64).max(1), &mut doc.view);
    }
    if resp.hovered() && y.va != 0 {
        doc.view.hot_name = Some(y.va);
    }
    if goes(&resp) {
        actions.push(visit(img, y));
    }
    menu(&resp, |ui| {
        ui.set_width(230.0);
        if let Some(o) = img.va_to_offset(y.va).filter(|_| y.va != 0)
            && let Some(a) = open_menu(ui, Action::Goto(o))
        {
            actions.push(a);
        }
        ui.add_enabled_ui(y.va != 0, |ui| {
            if menu_item(ui, ph::GIT_BRANCH, "Find references", &commands::menu_keys(Cmd::Xrefs)) {
                actions.push(Action::FindRefs(y.va));
            }
            if menu_item(ui, ph::PENCIL_SIMPLE, "Rename…", &commands::menu_keys(Cmd::Rename)) {
                actions.push(Action::AskName(y.va));
            }
        });
        if y.source == Source::User && menu_item(ui, ph::ARROW_COUNTER_CLOCKWISE, "Restore automatic name", "") {
            actions.push(Action::Rename(y.va, String::new()));
        }
        if y.source == Source::Seen && menu_item(ui, ph::CHECK, "Keep this name", "") {
            actions.push(Action::Rename(y.va, y.name.clone()));
        }
        if matches!(y.source, Source::Derived | Source::Seen) && menu_item(ui, ph::X, "Remove this name", "") {
            actions.push(Action::Unname(y.va));
        }
        stop_menu(ui, stop_at(doc, look, img, y), actions);
        if menu_item(ui, ph::COPY, "Copy name", "") {
            actions.push(Action::CopyText(y.name.clone(), "Name copied"));
        }
        if let Some(raw) = &y.raw
            && menu_item(ui, ph::COPY_SIMPLE, if raw.starts_with(['?', '_', '.']) { "Copy mangled name" } else { "Copy original name" }, "")
        {
            actions.push(Action::CopyText(raw.to_string(), "Name copied"));
        }
        ui.add_enabled_ui(y.va != 0, |ui| {
            if menu_item(ui, ph::HASH, "Copy address", "") {
                actions.push(Action::CopyText(format!("{:X}", y.va), "Address copied"));
            }
        });
    });
    if !resp.context_menu_opened() {
        resp.on_hover_ui(|ui| {
            ui.set_max_width(420.0);
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(egui::RichText::new(&y.name).font(mono(12.0)).color(TEXT()));
            if let Some(raw) = &y.raw {
                ui.label(egui::RichText::new(&**raw).font(mono(11.0)).color(FAINT()));
            }
            let mut about = y.source.label().to_string();
            if y.size > 0 {
                about += &format!(", {}", plural(y.size as u64, "byte", "bytes"));
            }
            if !y.detail.is_empty() {
                about += &format!(", {}", y.detail);
            }
            ui.label(egui::RichText::new(about).font(theme::ui(11.5)).color(DIM()));
            if let Some(t) = said(doc, look, y.va) {
                ui.label(egui::RichText::new(t).font(theme::ui(11.5)).color(DIM()));
            }
        });
    }
}

#[derive(Clone, Copy, Default)]
struct Scroll {
    /// In rows. f32 pixels would wobble by whole pixels far down a list this long.
    at: f64,
    to: f64,
    reveal: Option<usize>,
    tag: u64,
}

/// Virtualised rows filling the rest of the panel, exact at any length.
/// The list starts over when `tag` changes and scrolls to `reveal` when that changes.
fn rows(ui: &mut Ui, height: f32, n: usize, tag: u64, reveal: Option<usize>, mut f: impl FnMut(&mut Ui, usize)) {
    let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let key = ui.scope_id().with("rows");
    let mut s: Scroll = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    if s.tag != tag {
        s = Scroll { tag, reveal: None, ..Default::default() };
    }
    let view = (area.height() / height) as f64;
    let max = (n as f64 - view).max(0.0);
    if ui.rect_contains_pointer(area) {
        let d = (ui.input(|i| i.smooth_scroll_delta().y) / height) as f64;
        (s.at, s.to) = (s.at - d, s.to - d);
    }
    if reveal != s.reveal {
        s.reveal = reveal;
        if let Some(r) = reveal.map(|r| r as f64) {
            s.to = s.to.clamp((r + 1.5 - view).min(r), (r - 0.5).max(0.0));
        }
    }

    let bar = (max > 0.0).then(|| {
        let track = Rect::from_min_max(pos2(area.right() - 7.0, area.top()), area.max);
        let len = (track.height() * (view / n as f64) as f32).max(28.0);
        (track, len)
    });
    let grip = key.with("grip");
    if let Some((track, len)) = bar
        && let Some(p) = ui.ctx().read_response(grip).filter(|r| r.is_pointer_button_down_on()).and_then(|r| r.interact_pointer_pos())
    {
        s.to = ((p.y - track.top() - len / 2.0) / (track.height() - len)).clamp(0.0, 1.0) as f64 * max;
        s.at = s.to;
    }
    (s.at, s.to) = (s.at.clamp(0.0, max), s.to.clamp(0.0, max));
    if anim::approach(&mut s.at, s.to, 26.0, anim::dt(ui.ctx()), 0.01) {
        ui.ctx().request_repaint();
    }

    let first = s.at.floor() as usize;
    let top = area.top() - (s.at.fract() * height as f64) as f32;
    let clip = ui.clip_rect().intersect(area.expand2(vec2(4.0, 0.0)));
    for i in first..n.min(first + view.ceil() as usize + 1) {
        let r = Rect::from_min_size(pos2(area.left(), top + (i - first) as f32 * height), vec2(area.width(), height));
        let mut child = ui.new_child(UiBuilder::new().id_salt(("row", i)).max_rect(r));
        child.set_clip_rect(clip);
        child.spacing_mut().item_spacing.y = 0.0;
        f(&mut child, i);
    }
    if let Some((track, len)) = bar {
        let resp = ui.interact(track, grip, Sense::click_and_drag());
        let near = anim::toggle(ui.ctx(), grip.with("near"), resp.hovered() || resp.dragged(), 0.12);
        let y = track.top() + (track.height() - len) * (s.at / max) as f32;
        let w = 3.0 + 3.0 * near;
        ui.painter().rect_filled(Rect::from_min_size(pos2(track.right() - w, y), vec2(w, len)), w / 2.0, mix(LINE_STRONG(), FAINT(), near));
    }
    ui.data_mut(|d| d.insert_temp(key, s));
}
