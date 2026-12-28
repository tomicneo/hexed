//! "Find anything": commands and names, go-to, symbol search, type search and questions in one overlay.
//!
//! What is typed without a prefix is looked for among the commands at once, and among symbols, types, source files
//! and strings away from the frame, see `names`. How good a match is decides what comes first: commands with a word
//! that begins with the text, then names that are equal to it or begin with it, then all others. Nothing that is on
//! screen makes way for what is found later, and Enter waits for the names where they could come first.
mod names;

use super::{
    anim,
    commands::{self, Cmd},
    doc::{Action, Doc},
    look::Look,
    offers,
    panels::types::{guesses, origin},
    panes::{self, Do, View},
    session::{self, Asking},
    settings::Settings,
    source, stage,
    theme::{self, *},
    themes::{
        Here, faces,
        skin::{self, Skin},
    },
    trail,
    widgets::*,
};
use crate::{
    core::{
        ask::{Ask, Mistake, Value},
        expr,
        jobs::{self, Job},
    },
    dbg::{Breakpoint, Command, Place, Then, Trigger, moment::{self, When}},
    re::{
        eval::Naming,
        image::{Image, SymbolKind, qualified},
        links,
        sym::Source,
        types::{Kind, Mark, Type, Types, parse, read},
    },
};
use eframe::egui::{
    self, Align, Align2, Color32, Context, Event, Frame, Id, Key, Layout, Modal, Modifiers, Order, Rect, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, WidgetInfo, pos2,
    text::{LayoutJob, TextFormat, TextWrapping},
    vec2,
};
use names::{Found, Leads, Name};
use rayon::prelude::*;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Mode {
    /// Commands and all that has a name.
    #[default]
    Commands,
    /// Address expression with a live preview. Typing `:` first also selects this.
    Goto,
    /// Symbols and sections. Typing `@` first also selects this.
    Symbols,
    /// Types to interpret the bytes at the cursor as. Typing `#` first also selects this.
    Types,
    /// A question about the program, answered while it is typed. Typing `=` first also selects this.
    Ask,
    /// One line that a command needs, see `Prompt`.
    Prompt,
    /// The themes, each shown while it is selected.
    Themes,
    /// Source files of the program. Typing `/` first also selects this.
    Files,
}

/// What a command wants to know, for all these breakpoints. One that is set in the program comes with its
/// number.
#[derive(Clone, PartialEq, Debug)]
pub enum Prompt {
    Condition(Vec<(Option<u32>, Breakpoint)>),
    Log(Vec<(Option<u32>, Breakpoint)>),
    /// What a call that is skipped should have returned. `pops`: how many bytes of arguments it would
    /// have taken off the stack, if that is known.
    Returned { pops: Option<u16> },
    /// What has to hold for the program to stop again. Nothing is set for it.
    Until,
}

const WIDTH: f32 = 600.0;
const ROW: f32 = 36.0;
/// Types get a second line for the bytes read as that type.
const TYPE_ROW: f32 = 46.0;
const MAX_ROWS: usize = 10;
const MAX_SHOWN: usize = 500;
const RECENT: usize = 5;
/// So good is a command with a word that begins with the text.
const WORD: i32 = 1200;
/// How long the lines of the text before may stand, in seconds, while names are looked for.
const PATIENCE: f64 = 0.1;
/// What the first character of a text asks for, for the list of shortcuts.
pub const PREFIXES: &[(&str, &str)] = &[("Go to a place", ":"), ("Symbols", "@"), ("Types", "#"), ("Work something out", "="), ("Source files", "/")];
const TRUE: &str = "True";
const FALSE: &str = "False";
const NO_ANSWER: &str = "No answer";
const NOT_ZERO: &str = "is not 0";
const ZERO: &str = "The result is 0";
const LOOKING: &str = "Looking through the names…";
const NOTHING: &str = "Nothing is called that";
const IN_BYTES: &str = "In the bytes";
const READING: &str = "Reading strings…";

/// A line of the list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum At {
    /// Of the source list, by its index.
    Nth(usize),
    /// Of what `Names` has, by its index.
    Name(usize),
    /// Only says what follows, and cannot be chosen.
    Title(&'static str),
}

/// The line and the characters that matched.
type Hit = (At, Vec<usize>);
/// How good a line of the source list is, its index, and the characters that matched.
type Rated = (i32, (usize, Vec<usize>));

/// What is looked for by name besides the commands.
#[derive(Default)]
struct Names {
    /// The text, the document and its revision, and since when they are looked for.
    of: Option<(String, u64, u64)>,
    since: f64,
    job: Option<Job<Found>>,
    found: Option<Found>,
    /// The strings, where they were not read yet at first.
    rest: Option<Job<names::Part>>,
    waits: bool,
    /// The lines made of all that.
    lines: Vec<Name>,
}

/// What was pressed while the list was still that of the text before.
#[derive(Default)]
struct Later {
    down: isize,
    enter: bool,
}

#[derive(Default)]
pub struct Palette {
    pub open: bool,
    mode: Mode,
    query: String,
    selected: usize,
    /// Names of the saved layouts.
    pub layouts: Vec<String>,
    /// hexed did not start the program itself.
    pub attached: bool,
    /// What the settings call them, and how they look.
    themes: Vec<(String, Skin)>,
    /// The theme selected, and since when.
    trying: (String, f64),
    prompt: Option<Prompt>,
    /// The user last worked in a text, so a question begins in its words.
    pub in_text: bool,
    /// The disassembly had the keyboard, so a number is rather an address.
    pub in_code: bool,
    /// The question is in the words of the program and not in hexed's.
    own: bool,
    /// The question last read, and what it was read for: names are looked up only once.
    read: Option<(Asked, Result<Ask, Mistake>)>,
    /// Most recently run first.
    recent: Vec<String>,
    hits: Vec<Hit>,
    total: usize,
    /// What `hits` was computed for.
    hits_for: Option<Sought>,
    /// The same for commands without the names, which are still looked for.
    partly_for: Option<Sought>,
    names: Names,
    later: Later,
    /// What the user went to with the arrows or the pointer. It stays chosen whatever else changes.
    chosen: Option<String>,
    /// Guesses for the cursor when the palette opened, best first.
    guesses: Vec<Mark>,
    just_opened: bool,
    /// The text was not typed, so the caret has to be put behind it.
    given: bool,
    scroll_to: bool,
    /// Something is still fading out.
    visible: bool,
}

/// Text as it would be kept, document, its revision, and the stop.
type Asked = (String, u64, u64, Option<(When, u64)>);
/// What lines are for: mode, text, document, how many there are to choose from, and the revision.
type Sought = (Mode, String, u64, usize, u64);

/// Select a part of what is typed, or put the caret somewhere.
fn select(ctx: &Context, range: egui::text::CCursorRange) {
    let id = Id::unique("palette-field");
    let mut st = TextEdit::load_state(ctx, id).unwrap_or_default();
    st.cursor.set_char_range(Some(range));
    TextEdit::store_state(ctx, id, st);
}

/// Room for matching, reused from one name to the next.
#[derive(Default)]
struct Scratch {
    chars: Vec<char>,
    low: Vec<char>,
    /// Characters of the last match.
    hits: Vec<usize>,
}

/// Score `text` against a lowercase `query`; higher is better.
fn fuzzy(query: &str, text: &str) -> Option<(i32, Vec<usize>)> {
    let mut room = Scratch::default();
    score(query, text, &mut room).map(|s| (s, room.hits))
}

fn score(query: &str, text: &str, Scratch { chars, low, hits }: &mut Scratch) -> Option<i32> {
    hits.clear();
    if query.is_empty() {
        return Some(0);
    }
    // Most names fail here, before anything is allocated for them.
    if query.is_ascii() && text.is_ascii() {
        let mut rest = text.bytes();
        if !query.bytes().filter(|b| !b.is_ascii_whitespace()).all(|q| rest.any(|b| b.to_ascii_lowercase() == q)) {
            return None;
        }
    }
    chars.clear();
    chars.extend(text.chars());
    low.clear();
    low.extend(chars.iter().map(|c| c.to_ascii_lowercase()));
    let starts = |i: usize| i == 0 || !chars[i - 1].is_alphanumeric() || (chars[i].is_uppercase() && chars[i - 1].is_lowercase());
    let q: Vec<char> = query.chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let whole: Vec<char> = query.trim().chars().collect();
    let length_cost = (chars.len() as i32 / 4).min(40);

    // A contiguous run beats any scattered match, more so at a word start.
    let runs = low.windows(whole.len()).enumerate().filter(|(_, w)| *w == whole).map(|(i, _)| i);
    if let Some(i) = runs.max_by_key(|&i| (starts(i), std::cmp::Reverse(i))) {
        let bonus = if i == 0 { 400 } else if starts(i) { 250 } else { 100 };
        let exact = if whole.len() == low.len() { 400 } else { 0 };
        hits.extend(i..i + whole.len());
        return Some(1000 + bonus + exact - length_cost);
    }
    // Otherwise a subsequence, preferring to jump to word starts.
    let mut at = 0;
    let mut score = 0;
    for (k, c) in q.iter().enumerate() {
        let next = |from: usize, word: bool| (from..low.len()).find(|&i| low[i] == *c && (!word || starts(i)));
        let adjacent = (k > 0 && low.get(at) == Some(c)).then_some(at);
        // Only skip to a word start if the rest can still match from there.
        let word = next(at, true).filter(|&i| {
            let mut p = i + 1;
            q[k + 1..].iter().all(|c| match (p..low.len()).find(|&i| low[i] == *c) {
                Some(i) => {
                    p = i + 1;
                    true
                }
                None => false,
            })
        });
        let i = adjacent.or(word).or_else(|| next(at, false))?;
        score += if adjacent.is_some() { 12 } else if starts(i) { 15 } else { 1 } - ((i - at) as i32).min(10);
        hits.push(i);
        at = i + 1;
    }
    // Letters strewn at random are noise, not a match.
    (score > 0).then_some(score - length_cost)
}

/// Section or symbol, addressed by one index: sections first.
struct Item<'a> {
    name: &'a str,
    icon: &'static str,
    kind: &'static str,
    detail: &'a str,
    offset: Option<u64>,
    /// 0 where it has none, as an export that is only forwarded.
    va: u64,
}

/// The best `MAX_SHOWN` of `found`, in order.
fn best<T: Send>(found: &mut Vec<T>, key: impl Fn(&T) -> (i32, usize)) {
    if found.len() > MAX_SHOWN {
        found.select_nth_unstable_by_key(MAX_SHOWN, &key);
        found.truncate(MAX_SHOWN);
    }
    found.sort_by_key(key);
}

/// Only the name, since a search asks for every one of them.
fn item_name(img: &Image, i: usize) -> &str {
    img.sections.get(i).map_or_else(|| &*img.symbols[i - img.sections.len()].name, |s| &s.name)
}

/// How well a section or symbol matches, by its name alone or as `library!name`.
fn rate(q: &str, img: &Image, own: &str, i: usize, room: &mut Scratch) -> Option<i32> {
    let name = item_name(img, i);
    score(q, name, room).or_else(|| {
        let (library, q) = qualified(q)?;
        let y = img.symbols.get(i.checked_sub(img.sections.len())?)?;
        score(q, name, room).filter(|_| img.within(y, own, library))
    })
}

/// What to light up in a name that matches.
fn lit(q: &str, name: &str) -> Vec<usize> {
    fuzzy(q, name).or_else(|| fuzzy(qualified(q)?.1, name)).map_or(vec![], |f| f.1)
}

fn item(img: &Image, i: usize) -> Option<Item<'_>> {
    if let Some(s) = img.sections.get(i) {
        return Some(Item { name: &s.name, icon: ph::ROWS, kind: "section", detail: "", offset: (s.size > 0).then_some(s.offset), va: s.va });
    }
    let s = img.symbols.get(i - img.sections.len())?;
    let (icon, kind) = match s.kind {
        SymbolKind::Import => (ph::ARROW_DOWN_LEFT, "import"),
        SymbolKind::Export => (ph::ARROW_UP_RIGHT, "export"),
        SymbolKind::Symbol => (ph::FUNCTION, if s.source == Source::User { "yours" } else { "symbol" }),
    };
    Some(Item { name: &s.name, icon, kind, detail: &s.detail, offset: img.va_to_offset(s.va), va: s.va })
}

/// A type on offer. Row 0 is what was typed, if that is a type of its own; then come the
/// guesses for the cursor, then every type there is.
struct Offer {
    ty: Type,
    /// The same as written in C.
    name: String,
    lib: String,
    at: u64,
    size: u64,
    guess: Option<Mark>,
}

/// Library and position of the `i`th type overall.
fn type_at(types: &Types, mut i: usize) -> Option<(usize, usize)> {
    for (n, l) in types.libs.iter().enumerate() {
        if i < l.defs.len() {
            return Some((n, i));
        }
        i -= l.defs.len();
    }
    None
}

fn type_count(types: &Types) -> usize {
    types.libs.iter().map(|l| l.defs.len()).sum()
}

/// Whether a more trusted library has another type of this name.
fn shadowed(types: &Types, lib: usize, name: &str) -> bool {
    let l = &types.libs[lib];
    // `_PEB` is only the other way to write `PEB`.
    let twin = name.strip_prefix('_').is_some_and(|n| matches!(l.get(name).map(|d| &d.kind), Some(Kind::Alias(Type::Named(to))) if **to == *n));
    twin || types.libs[..lib].iter().any(|l| l.get(name).is_some())
}

fn offer(doc: &Doc, guesses: &[Mark], query: &str, i: usize) -> Option<Offer> {
    let types = &doc.know.types;
    let sel = doc.selected();
    if i == 0 {
        let ty = parse::expr(query.trim(), types).ok()?;
        return Some(Offer { name: read::name(&ty), lib: String::new(), at: sel.start, size: types.size_of(&ty), ty, guess: None });
    }
    if let Some(m) = guesses.get(i - 1) {
        return Some(Offer { ty: m.ty.clone(), name: read::name(&m.ty), lib: String::new(), at: m.range.start, size: types.size_of(&m.ty), guess: Some(m.clone()) });
    }
    let (lib, n) = type_at(types, i - 1 - guesses.len())?;
    let l = &types.libs[lib];
    let d = &l.defs[n];
    let (size, mut ty) = (d.size as u64, Type::Named(d.name.clone()));
    let selected = sel.end - sel.start;
    // A selection of several is an array.
    if size > 0 && selected > size && selected.is_multiple_of(size) && selected / size <= u32::MAX as u64 {
        ty = Type::Array(Box::new(ty), (selected / size) as u32);
    }
    Some(Offer { name: read::name(&ty), lib: l.name.clone(), at: sel.start, size, ty, guess: None })
}

fn item_count(doc: &Doc) -> usize {
    doc.image.as_ref().map_or(0, |i| i.sections.len() + i.symbols.len())
}

impl Palette {
    /// The source files of the program.
    pub fn files(&mut self) {
        self.show_mode(Mode::Files);
    }

    pub fn show_mode(&mut self, mode: Mode) {
        self.open = true;
        self.just_opened = true;
        self.visible = true;
        self.mode = mode;
        self.query.clear();
        self.own = self.in_text;
        self.reset();
    }

    /// Open for a question.
    pub fn ask(&mut self, text: String) {
        self.show_mode(Mode::Ask);
        self.write(source::say::shown(&text));
        self.given = true;
    }

    /// Open to choose a theme, beginning with the running one.
    pub fn pick_theme(&mut self, ctx: &Context, s: &Settings) {
        faces::load_all(ctx);
        self.themes = skin::names(&s.themes).into_iter().map(|(key, _)| (key.clone(), skin::find(&key, &s.themes))).collect();
        self.show_mode(Mode::Themes);
        self.selected = self.themes.iter().position(|t| t.0 == s.theme).unwrap_or(0);
        self.trying = (s.theme.clone(), 0.0);
    }

    /// Shows the theme that is selected, once it has been for a moment. Nothing is left of it when the
    /// palette is closed.
    fn try_on(&mut self, ctx: &Context) {
        let Some(&(At::Nth(n), _)) = self.hits.get(self.selected) else { return };
        let Some((key, _)) = self.themes.get(n) else { return };
        let now = ctx.input(|i| i.time);
        if self.trying.0 != *key {
            self.trying = (key.clone(), now);
        }
        let left = 0.12 - (now - self.trying.1);
        if left > 0.0 {
            ctx.request_repaint_after_secs(left as f32);
        } else {
            theme::try_on(ctx, key);
        }
    }

    /// Open for something a command needs to know, beginning with what is there.
    pub fn prompt(&mut self, p: Prompt) {
        self.show_mode(Mode::Prompt);
        match &p {
            Prompt::Condition(all) => self.write(source::say::shown(&all[0].1.condition)),
            Prompt::Log(all) => self.write(source::say::log_shown(&all[0].1.log)),
            Prompt::Returned { .. } => self.own = false,
            Prompt::Until => {}
        }
        self.given = true;
        self.prompt = Some(p);
    }

    /// Begin with a text that is there, in the words that it is in.
    fn write(&mut self, (text, own): (std::borrow::Cow<str>, bool)) {
        if !text.is_empty() {
            (self.query, self.own) = (text.into(), own);
        }
    }

    /// Whose words are read here if not hexed's, such as `C++`: only a question at a place with a text
    /// can be in those.
    fn language(&self, doc: Option<&Doc>, look: &Look) -> Option<&'static str> {
        let doc = doc?;
        match (self.mode, &self.prompt) {
            (Mode::Prompt, Some(Prompt::Condition(all) | Prompt::Log(all))) => source::say::language(doc, &all[0].1.place),
            (Mode::Ask, _) | (Mode::Prompt, Some(Prompt::Until)) => source::say::language(doc, Asking::new(doc, look).place()?),
            _ => None,
        }
    }

    fn reset(&mut self) {
        self.anew();
        (self.hits_for, self.partly_for, self.names) = (None, None, Names::default());
        // By the next time `+10` may count from elsewhere.
        self.read = None;
    }

    /// Another text begins at the top.
    fn anew(&mut self) {
        (self.selected, self.scroll_to, self.chosen, self.later) = (0, true, None, Later::default());
    }

    /// Whether what is typed may be in a string, so that they should be read.
    pub fn wants_strings(&self) -> bool {
        self.open && self.mode == Mode::Commands && !self.query.trim().is_empty()
    }

    /// Whether names are still being looked for.
    pub fn busy(&self) -> bool {
        self.open && (self.names.job.is_some() || self.names.rest.is_some())
    }

    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        self.reset();
    }

    /// Draw if open. `doc` is the active file, if there is one.
    pub fn show(&mut self, ctx: &Context, doc: Option<&Doc>, look: &Look, actions: &mut Vec<Action>) {
        if !self.open && !self.visible {
            return;
        }
        let id = Id::unique("palette");
        if self.just_opened && ctx.data(|d| d.get_temp::<bool>(id)).is_none() {
            // Tell the animation it starts closed, so the first opening is animated too.
            anim::toggle(ctx, id.with("open"), false, 0.12);
            ctx.data_mut(|d| d.insert_temp(id, true));
        }
        let t = anim::open(ctx, id.with("open"), self.open, 0.12);
        if !self.open && t <= 0.0 {
            self.visible = false;
            return;
        }
        if self.open {
            if self.just_opened {
                self.guesses = doc.map(guesses).unwrap_or_default();
            }
            self.own &= !matches!(self.mode, Mode::Ask | Mode::Prompt) || self.language(doc, look).is_some();
        }
        let mut defs = self.rows(doc, look);
        if self.open {
            let mode = self.mode;
            self.input(ctx, doc, look, &defs, actions);
            if self.mode != mode {
                defs = self.rows(doc, look);
            }
        }
        self.search(ctx, &defs, doc, look);
        let mode = self.mode;
        self.catch_up(ctx, &defs, doc, actions);
        if self.mode != mode {
            defs = self.rows(doc, look);
            self.search(ctx, &defs, doc, look);
        }

        let screen = ctx.content_rect();
        let width = WIDTH.min(screen.width() - 32.0);
        let top = (screen.height() * 0.13).min(120.0);
        let area = Modal::default_area(id).anchor(Align2::CENTER_TOP, vec2(0.0, top - 10.0 * (1.0 - t))).order(Order::Foreground).fade_in(false).interactable(self.open);
        let frame = Frame::NONE.fill(fade(RAISED(), t)).stroke(Stroke::new(1.0, fade(LINE_STRONG(), t))).corner_radius(14.0).shadow(egui::Shadow {
            offset: [0, 14],
            blur: 44,
            spread: 0,
            color: fade(SHADOW(), t),
        });
        stage::scrim(ctx, t);
        let modal = Modal::new(id).area(area).backdrop_color(Color32::TRANSPARENT).frame(frame);
        let r = modal.show(ctx, |ui| {
            ui.multiply_opacity(t);
            ui.set_width(width);
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            self.field(ui, doc);
            hline(ui);
            ui.add_space(6.0);
            let chosen = match self.mode {
                Mode::Goto => self.goto(ui, doc, look, actions),
                Mode::Prompt => self.preview(ui, doc, look),
                Mode::Ask => {
                    self.answer(ui, doc, look);
                    if defs.is_empty() { None } else { self.list(ui, &defs, doc) }
                }
                _ => self.list(ui, &defs, doc),
            };
            ui.add_space(6.0);
            hline(ui);
            self.footer(ui, doc, look);
            chosen
        });
        sheet(ctx, &r, t);
        if self.open && self.mode == Mode::Themes {
            self.try_on(ctx);
        }
        if let Some(i) = r.inner {
            self.choose(i, &defs, doc, actions);
        }
        if self.open && r.backdrop_response.clicked() {
            self.close(ctx);
        }
        if !self.open {
            self.close(ctx);
        }
        self.just_opened = false;
    }

    fn close(&mut self, ctx: &Context) {
        self.open = false;
        // The lines stay while it fades out.
        (self.names.job, self.names.rest) = (None, None);
        // With nothing focused, the app hands the keyboard back to the grid.
        ctx.memory_mut(|m| m.surrender_focus(Id::unique("palette-field")));
        ctx.request_repaint();
    }

    /// The lines of the list that do something.
    fn rows(&mut self, doc: Option<&Doc>, look: &Look) -> Vec<Entry> {
        match (self.mode, doc) {
            (Mode::Commands, _) => available(doc, &self.layouts, look, self.attached),
            (Mode::Themes, _) => self.themes.iter().map(|(key, s)| Entry::new(&*s.name, ph::PALETTE, Action::Theme(key.clone()))).collect(),
            (Mode::Files, Some(d)) => files(d),
            (Mode::Ask, Some(d)) if self.own => own_deeds(d, look, &self.query),
            (Mode::Ask, Some(d)) => match self.understood(d, look) {
                Ok(ask) => deeds(d, look, &self.query, &ask),
                Err(_) => vec![],
            },
            _ => vec![],
        }
    }

    /// The question as typed, with its names looked up.
    fn understood(&mut self, doc: &Doc, look: &Look) -> Result<Ask, Mistake> {
        let key = (self.query.clone(), doc.id, doc.revision, look.moment.map(|m| (m.when, m.view.stop)));
        if self.read.as_ref().is_none_or(|r| r.0 != key) {
            self.read = Some((key, Asking::new(doc, look).read(&self.query)));
        }
        self.read.as_ref().unwrap().1.clone()
    }

    fn input(&mut self, ctx: &Context, doc: Option<&Doc>, look: &Look, defs: &[Entry], actions: &mut Vec<Action>) {
        ctx.memory_mut(|m| m.request_focus(Id::unique("palette-field")));
        if self.just_opened {
            // The keystroke that opened us is not a query.
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Text(_) | Event::Key { .. })));
            return;
        }
        let key = |k| ctx.input_mut(|i| i.count_and_consume_key(Modifiers::NONE, k));
        // With Shift it opens in a tab, and with Ctrl beside.
        let enter = || key(Key::Enter) + ctx.input_mut(|i| i.count_and_consume_key(Modifiers::COMMAND, Key::Enter)) > 0;
        if key(Key::Escape) > 0 {
            self.close(ctx);
            return;
        }
        if self.query.is_empty() && !matches!(self.mode, Mode::Commands | Mode::Prompt) && key(Key::Backspace) > 0 {
            self.set_mode(Mode::Commands);
            return;
        }
        if self.language(doc, look).is_some() && key(Key::Tab) > 0 {
            self.own = !self.own;
            self.read = None;
            return;
        }
        if self.mode == Mode::Goto {
            let all = doc.map(|d| readings(d, look, &self.query, self.in_code)).unwrap_or_default();
            if !all.is_empty() {
                let step = key(Key::ArrowDown) as isize - key(Key::ArrowUp) as isize;
                self.selected = (self.selected.min(all.len() - 1) as isize + step).rem_euclid(all.len() as isize) as usize;
            }
            if enter() && let Some(doc) = doc {
                let to = all.get(self.selected).map(|r| r.at).or_else(|| evaluate(doc, look, &self.query).ok()).map(Action::Goto);
                if let Some(a) = to.or_else(|| Some(lead(doc, look, session::function(doc, look, &self.query)?.ok()?.va))) {
                    actions.push(a);
                    self.close(ctx);
                }
            }
            return;
        }
        if self.mode == Mode::Prompt {
            if enter() && let Some(Ok(a)) = doc.zip(self.prompt.as_ref()).map(|(d, p)| told(d, look, p, &self.query, self.own)) {
                actions.extend(a);
                self.close(ctx);
            }
            return;
        }
        let step = key(Key::ArrowDown) as isize - key(Key::ArrowUp) as isize;
        let page = key(Key::PageDown) as isize - key(Key::PageUp) as isize;
        let enter = enter();
        if step == 0 && page == 0 && !enter {
            return;
        }
        // What was typed since the last frame counts for these keys.
        self.search(ctx, defs, doc, look);
        if self.hits_for.is_none() && (self.partly_for.is_none() || self.choices() == 0) {
            if let Some(doc) = doc.filter(|_| enter && step == 0 && self.later.down == 0) {
                // A command that no name can come before need not wait for them.
                let lines = std::mem::take(&mut self.names.lines);
                let sure = self.sure(defs, doc, look);
                if sure.is_empty() {
                    self.names.lines = lines;
                } else {
                    (self.hits, self.selected) = (sure, 0);
                    self.choose(0, defs, Some(doc), actions);
                    if !self.open {
                        self.close(ctx);
                    }
                    return;
                }
            }
            self.later.down += step;
            self.later.enter |= enter;
            return;
        }
        self.step(step, page, defs, doc);
        if enter {
            self.choose(self.selected, defs, doc, actions);
            if !self.open {
                self.close(ctx);
            }
        }
    }

    /// Go down so many lines, or up, and so many pages.
    fn step(&mut self, by: isize, pages: isize, defs: &[Entry], doc: Option<&Doc>) {
        let n = self.hits.len() as isize;
        if n == 0 || by == 0 && pages == 0 {
            return;
        }
        let before = self.selected;
        self.selected = (self.selected as isize + by).rem_euclid(n) as usize;
        if pages != 0 {
            self.selected = (self.selected as isize + pages * (MAX_ROWS as isize - 1)).clamp(0, n - 1) as usize;
        }
        self.pass_titles(by >= 0);
        self.scroll_to |= self.selected != before;
        self.chosen = self.label(self.selected, defs, doc);
    }

    /// Does what was pressed before the lines were there, now that they are.
    fn catch_up(&mut self, ctx: &Context, defs: &[Entry], doc: Option<&Doc>, actions: &mut Vec<Action>) {
        if !self.open || self.hits_for.is_none() {
            return;
        }
        let Later { down, enter } = std::mem::take(&mut self.later);
        self.step(down, 0, defs, doc);
        if enter {
            self.choose(self.selected, defs, doc, actions);
            if !self.open {
                self.close(ctx);
            }
        }
    }

    /// Lines that only say what follows cannot be chosen.
    fn pass_titles(&mut self, down: bool) {
        let n = self.hits.len();
        for _ in 0..n {
            if !matches!(self.hits.get(self.selected), Some((At::Title(_), _))) {
                break;
            }
            self.selected = if down { (self.selected + 1) % n } else { (self.selected + n - 1) % n };
        }
    }

    /// What a line is known by when the list is made anew.
    fn label(&self, i: usize, defs: &[Entry], doc: Option<&Doc>) -> Option<String> {
        match (self.hits.get(i)?.0, self.mode) {
            (At::Title(_), _) => None,
            (At::Name(n), _) => self.names.lines.get(n).map(|l| format!("{} {}", l.name, l.place)),
            (At::Nth(n), Mode::Symbols) => doc.filter(|d| n < item_count(d)).and_then(|d| Some(item_name(d.image.as_ref()?, n).into())),
            (At::Nth(n), Mode::Types) => offer(doc?, &self.guesses, &self.query, n).map(|o| o.name),
            (At::Nth(n), _) => defs.get(n).map(|d| d.name.clone()),
        }
    }

    /// After the list was made anew: what the user went to stays chosen, and otherwise the best is.
    fn settle(&mut self, defs: &[Entry], doc: Option<&Doc>) {
        let last = self.hits.len().saturating_sub(1);
        let again = self.chosen.as_ref().and_then(|c| (0..self.hits.len()).find(|i| self.label(*i, defs, doc).as_ref() == Some(c)));
        // The themes begin at the one that is on.
        self.selected = again.unwrap_or(if self.mode == Mode::Commands { 0 } else { self.selected.min(last) });
        self.pass_titles(true);
    }

    fn choose(&mut self, i: usize, defs: &[Entry], doc: Option<&Doc>, actions: &mut Vec<Action>) {
        let n = match self.hits.get(i) {
            Some((At::Nth(n), _)) => n,
            Some((At::Name(n), _)) => {
                match self.names.lines.get(*n).map(|l| l.leads.clone()) {
                    Some(Leads::To(a)) => {
                        actions.push(a);
                        self.open = false;
                    }
                    Some(Leads::On(mode, text)) => {
                        self.set_mode(mode);
                        (self.query, self.given) = (text, true);
                    }
                    Some(Leads::Nowhere) | None => {}
                }
                return;
            }
            Some((At::Title(_), _)) | None => return,
        };
        match self.mode {
            Mode::Commands => {
                let Some(d) = defs.get(*n) else { return };
                if let Err(why) = d.state {
                    actions.push(Action::Error(format!("{}: {}", d.name, small_first(why))));
                    self.open = false;
                    return;
                }
                if !d.here {
                    self.recent.retain(|c| *c != d.name);
                    self.recent.insert(0, d.name.clone());
                    self.recent.truncate(RECENT);
                }
                actions.push(d.act.clone());
            }
            Mode::Files => {
                let Some(Action::Line { file, .. }) = defs.get(*n).map(|d| &d.act) else { return };
                actions.push(Action::Line { file: file.clone(), line: numbered(&self.query).1.unwrap_or(1) });
            }
            Mode::Ask | Mode::Themes => {
                let Some(d) = defs.get(*n) else { return };
                actions.push(d.act.clone());
            }
            Mode::Symbols => {
                let Some(it) = doc.and_then(|d| item(d.image.as_ref()?, *n)) else { return };
                actions.push(match it.offset {
                    Some(o) => Action::Goto(o),
                    None => Action::Toast(format!("{} has no bytes in this file", it.name)),
                });
            }
            Mode::Types => {
                let Some(o) = doc.and_then(|d| offer(d, &self.guesses, &self.query, *n)) else { return };
                actions.push(Action::SetType(o.at, o.name, o.guess.map(|g| g.name).unwrap_or_default()));
            }
            Mode::Goto | Mode::Prompt => {}
        }
        self.open = false;
    }

    fn search(&mut self, ctx: &Context, defs: &[Entry], doc: Option<&Doc>, look: &Look) {
        if !self.open {
            return;
        }
        let count = match self.mode {
            Mode::Symbols => doc.map_or(0, item_count),
            Mode::Types => doc.map_or(0, |d| type_count(&d.know.types)),
            _ => defs.len(),
        };
        let key = (self.mode, self.query.clone(), doc.map_or(0, |d| d.id), count, doc.map_or(0, |d| d.revision));
        if let Some(doc) = doc.filter(|_| self.mode == Mode::Commands && self.query.trim().chars().count() >= names::LEAST) {
            return self.search_names(ctx, defs, doc, look, key);
        }
        if self.hits_for.as_ref() == Some(&key) {
            return;
        }
        let q = if self.mode == Mode::Files { numbered(&self.query).0 } else { &self.query }.to_lowercase();
        let blank = q.trim().is_empty();
        let mut matched = None;
        let mut found: Vec<Rated> = match self.mode {
            Mode::Goto | Mode::Prompt => vec![],
            Mode::Themes => defs.iter().enumerate().filter_map(|(i, d)| fuzzy(&q, &d.name).map(|(s, h)| (s, (i, h)))).collect(),
            Mode::Ask => (0..count).map(|i| (0, (i, vec![]))).collect(),
            Mode::Types => match doc {
                Some(d) => self.types(d, &q, count),
                None => vec![],
            },
            Mode::Commands => self.commands(&q, defs).into_iter().map(|c| c.1).collect(),
            Mode::Files => defs.iter().enumerate().filter_map(|(i, d)| fuzzy(&q, &d.name).map(|(s, h)| (if blank { 0 } else { s }, (i, h)))).collect(),
            // The empty query lists in file order, so there is no need to score anything.
            Mode::Symbols if blank => (0..count.min(MAX_SHOWN)).map(|i| (0, (i, vec![]))).collect(),
            Mode::Symbols => match doc.and_then(|d| d.image.as_deref()) {
                Some(img) => {
                    let own = doc.map_or("", |d| &d.name);
                    // There can be hundreds of thousands, so what to light up is only
                    // worked out for those that will be shown.
                    let mut all: Vec<(i32, usize)> = (0..count).into_par_iter().map_init(Scratch::default, |room, i| Some((rate(&q, img, own, i, room)?, i))).flatten_iter().collect();
                    matched = Some(all.len());
                    best(&mut all, |&(s, i)| (-s, i));
                    all.into_iter().map(|(s, i)| (s, (i, lit(&q, item_name(img, i))))).collect()
                }
                None => vec![],
            },
        };
        self.total = match self.mode {
            Mode::Symbols if blank => count,
            Mode::Types if blank => self.guesses.len() + count,
            _ => matched.unwrap_or(found.len()),
        };
        // Only the best are shown, so only they need to be in order.
        best(&mut found, |(s, (i, _))| (-s, *i));
        self.hits = found.into_iter().map(|(_, (i, marks))| (At::Nth(i), marks)).collect();
        if self.mode == Mode::Commands && blank && defs.iter().any(|d| d.here) {
            let recent = self.hits.iter().take_while(|h| matches!(h.0, At::Nth(i) if self.recent.contains(&defs[i].name))).count();
            let here = (0..defs.len()).filter(|i| defs[*i].here).map(At::Nth);
            let titled: Vec<_> = [At::Title("At this stop")].into_iter().chain(here).chain([At::Title("All commands")]).map(|i| (i, vec![])).collect();
            self.hits.splice(recent..recent, titled);
        }
        self.names = Names::default();
        self.settle(defs, doc);
        (self.hits_for, self.partly_for) = (Some(key), None);
    }

    /// The commands that match, the best first, and whether each has a word that begins with the text.
    fn commands(&self, q: &str, defs: &[Entry]) -> Vec<(bool, Rated)> {
        let (word, blank) = (q.trim(), q.trim().is_empty());
        let score = |(i, d): (usize, &Entry)| {
            // What fits here comes under a title of its own, below what was run last.
            if blank && d.here {
                return None;
            }
            // The word for the very thing goes before a name that happens to have it somewhere. While only its
            // beginning is there, a name that shows it is the better guess.
            let lit = || d.name.to_lowercase().find(word).map_or(vec![], |at| (at..at + word.len()).collect());
            let whole = |a: &&str| a.strip_prefix(word).map(|rest| !rest.starts_with(char::is_alphanumeric));
            let meant = || d.also.iter().filter_map(whole).max().filter(|_| word.len() > 2).map(|whole| (if whole { 1300 } else { 1205 }, lit()));
            let (s, h) = fuzzy(q, &d.name).into_iter().chain(meant()).max_by_key(|f| f.0)?;
            let recent = self.recent.iter().position(|c| *c == d.name).map_or(0, |p| (RECENT - p) as i32);
            Some((s >= WORD, (if blank { recent * 1000 } else { s + recent * 20 }, (i, h))))
        };
        let mut all: Vec<_> = defs.iter().enumerate().filter_map(score).collect();
        all.sort_by_key(|(word, (s, (i, _)))| (!*word, -s, *i));
        all
    }

    // ---- Names ----

    fn search_names(&mut self, ctx: &Context, defs: &[Entry], doc: &Doc, look: &Look, key: Sought) {
        if self.hits_for.as_ref() == Some(&key) {
            return self.late_strings(ctx, doc);
        }
        let now = ctx.input(|i| i.time);
        let of = (self.query.clone(), doc.id, doc.revision);
        if self.names.of.as_ref() != Some(&of) {
            // More may be known by now than when the same text was typed. What was found stays until then.
            if self.names.of.as_ref().is_none_or(|o| (&o.0, o.1) != (&of.0, of.1)) {
                (self.hits_for, self.partly_for) = (None, None);
            }
            let lines = std::mem::take(&mut self.names.lines);
            self.names = Names { of: Some(of), since: now, job: Some(names::look(ctx, doc, self.query.to_lowercase())), lines, ..Default::default() };
        }
        match self.names.job.as_ref().map(Job::poll) {
            Some(jobs::Poll::Pending) => {
                let left = PATIENCE - (now - self.names.since);
                if self.hits_for.is_some() {
                    return;
                }
                if left > 0.0 {
                    // So short a time is no reason for the list to shrink and grow again.
                    return ctx.request_repaint_after_secs(left as f32);
                }
                if self.partly_for.as_ref() != Some(&key) {
                    self.hits = self.sure(defs, doc, look);
                    self.hits.push((At::Title(LOOKING), vec![]));
                    self.total = self.choices();
                    self.settle(defs, Some(doc));
                    self.partly_for = Some(key);
                }
                return;
            }
            Some(jobs::Poll::Ready(found)) => (self.names.found, self.names.job) = (Some(found), None),
            Some(jobs::Poll::Failed) => (self.names.found, self.names.job) = (Some(Found::default()), None),
            None => {}
        }
        self.gather(defs, doc, look);
        self.total = self.choices();
        self.settle(defs, Some(doc));
        (self.hits_for, self.partly_for) = (Some(key), None);
    }

    fn choices(&self) -> usize {
        self.hits.iter().filter(|h| !matches!(h.0, At::Title(_))).count()
    }

    fn line(&mut self, name: Name) {
        self.names.lines.push(name);
        self.hits.push((At::Name(self.names.lines.len() - 1), vec![]));
    }

    fn part(&mut self, title: &'static str, all: Vec<Name>) {
        self.hits.push((At::Title(title), vec![]));
        all.into_iter().for_each(|n| self.line(n));
    }

    /// The lines that nothing can come before: commands with a word that begins with the text, and the place
    /// that it is the address of.
    fn sure(&mut self, defs: &[Entry], doc: &Doc, look: &Look) -> Vec<Hit> {
        let words = self.commands(&self.query.to_lowercase(), defs).into_iter().filter(|c| c.0);
        self.names.lines.clear();
        let before = std::mem::replace(&mut self.hits, words.map(|(_, (_, (i, marks)))| (At::Nth(i), marks)).collect());
        address(doc, look, &self.query).into_iter().for_each(|n| self.line(n));
        std::mem::replace(&mut self.hits, before)
    }

    /// All lines, from what was found.
    fn gather(&mut self, defs: &[Entry], doc: &Doc, look: &Look) {
        let found = self.names.found.take().unwrap_or_default();
        self.hits = self.sure(defs, doc, look);
        let none = self.hits.is_empty();
        let (first, other): (Vec<_>, Vec<_>) = names::parts(&found, doc, &self.query).into_iter().partition(|p| p.1);
        let titled = !first.is_empty();
        first.into_iter().for_each(|p| self.part(p.0, p.2));
        let mut loose = self.commands(&self.query.to_lowercase(), defs).into_iter().filter(|c| !c.0).take(MAX_SHOWN).peekable();
        if titled && loose.peek().is_some() {
            self.hits.push((At::Title(if none { "Commands" } else { "More commands" }), vec![]));
        }
        self.hits.extend(loose.map(|(_, (_, (i, marks)))| (At::Nth(i), marks)));
        other.into_iter().for_each(|p| self.part(p.0, p.2));
        if self.hits.is_empty() {
            let text = self.query.trim().to_string();
            let why = session::function(doc, look, &text).and_then(Result::err).map(|e| Name { name: e, icon: ph::INFO, ..Default::default() });
            // Strings may still come.
            self.part(if found.strings.is_some() { NOTHING } else { IN_BYTES }, vec![Name { name: "Search the bytes for this text".into(), icon: ph::MAGNIFYING_GLASS, leads: Leads::To(Action::FindText(text)), ..Default::default() }]);
            why.into_iter().for_each(|n| self.line(n));
        }
        if found.strings.is_none() {
            self.names.waits = doc.strings.job.is_some() || doc.strings.read().is_some();
            if self.names.waits {
                self.hits.push((At::Title(READING), vec![]));
            } else if doc.len() > 0 {
                // Too many bytes to read them all only because somebody typed something.
                let leads = Leads::To(Action::Strings(self.query.trim().into()));
                self.part("Strings", vec![Name { name: "Look for it in Strings".into(), icon: ph::QUOTES, leads, ..Default::default() }]);
            }
        }
        self.names.found = Some(found);
    }

    /// Strings that were not read yet come below everything else, so that nothing moves for them.
    fn late_strings(&mut self, ctx: &Context, doc: &Doc) {
        if !self.names.waits {
            return;
        }
        let part = match self.names.rest.as_ref().map(Job::poll) {
            None => {
                self.names.rest = doc.strings.read().map(|all| names::look_in(ctx, all, self.query.to_lowercase()));
                return;
            }
            Some(jobs::Poll::Pending) => return,
            Some(jobs::Poll::Ready(p)) => p.below(),
            Some(jobs::Poll::Failed) => names::Part::default(),
        };
        (self.names.rest, self.names.waits) = (None, false);
        self.hits.pop_if(|h| h.0 == At::Title(READING));
        let all = names::texts(&part, doc, &self.query);
        if !all.is_empty() {
            self.part("Strings", all);
        } else if let Some(h) = self.hits.first_mut().filter(|h| h.0 == At::Title(IN_BYTES)) {
            h.0 = At::Title(NOTHING);
        }
        self.total = self.choices();
        if let Some(f) = &mut self.names.found {
            f.strings = Some(part);
        }
    }

    fn types(&self, doc: &Doc, q: &str, count: usize) -> Vec<Rated> {
        let types = &doc.know.types;
        let first = 1 + self.guesses.len();
        if q.trim().is_empty() {
            let own = (0..count.min(MAX_SHOWN)).filter(|&i| type_at(types, i).is_some_and(|(l, n)| !shadowed(types, l, &types.libs[l].defs[n].name)));
            return (1..first).chain(own.map(|i| i + first)).map(|i| (0, (i, vec![]))).collect();
        }
        let mut found: Vec<Rated> = (0..count)
            .into_par_iter()
            .filter_map(|i| {
                let (l, n) = type_at(types, i)?;
                let name = &types.libs[l].defs[n].name;
                let (s, h) = fuzzy(q, name)?;
                (!shadowed(types, l, name)).then_some((s, (i + first, h)))
            })
            .collect();
        for (i, m) in self.guesses.iter().enumerate() {
            // What already looks right here goes before the same name in the full list.
            found.extend(fuzzy(q, &read::name(&m.ty)).map(|(s, h)| (s + 50, (i + 1, h))));
        }
        // `LIST_ENTRY *` and `WCHAR[16]` are types in their own right, as are built-in ones.
        let whole = self.query.trim();
        if types.get(whole).is_none() && parse::expr(whole, types).is_ok() {
            found.push((i32::MAX, (0, vec![])));
        }
        found
    }

    fn field(&mut self, ui: &mut Ui, doc: Option<&Doc>) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
        let (icon, hint) = match self.mode {
            Mode::Commands if doc.is_some() => (ph::MAGNIFYING_GLASS, "Command, symbol, type, string or address"),
            Mode::Commands => (ph::MAGNIFYING_GLASS, "Run a command"),
            Mode::Themes => (ph::PALETTE, "Choose a theme"),
            Mode::Goto => (ph::ARROW_BEND_DOWN_RIGHT, "Address, symbol or expression"),
            Mode::Types => (ph::SHAPES, "Type name, such as UNICODE_STRING"),
            Mode::Symbols => (ph::AT, "Symbol or section name"),
            Mode::Files => (ph::FILE_MAGNIFYING_GLASS, "Source file, such as main.cpp:42"),
            Mode::Ask if self.own => (ph::EQUALS, "Variables, such as player->health > 5"),
            Mode::Ask => (ph::EQUALS, "Registers, names, [memory] and what to do with them"),
            Mode::Prompt => match self.prompt {
                Some(Prompt::Log(..)) if self.own => (ph::SCROLL, "What to log, such as pass {i}"),
                Some(Prompt::Condition(..)) if self.own => (ph::FUNNEL_SIMPLE, "Stop only when this is true, such as i == 12"),
                Some(Prompt::Log(..)) => (ph::SCROLL, "What to log, such as key = {text(rcx)}"),
                Some(Prompt::Returned { .. }) => (ph::SKIP_FORWARD, "What should it have returned?"),
                Some(Prompt::Until) if self.own => (ph::HOURGLASS, "Run until this is true, such as i == 12"),
                Some(Prompt::Until) => (ph::HOURGLASS, "Run until this is true, such as rax == 0"),
                _ => (ph::FUNNEL_SIMPLE, "Stop only when this is true, such as rcx == 5"),
            },
        };
        ui.painter().text(pos2(rect.left() + 18.0, rect.center().y), Align2::LEFT_CENTER, icon, theme::icon(18.0), LINK());
        let inner = Rect::from_min_max(pos2(rect.left() + 48.0, rect.top()), pos2(rect.right() - 18.0, rect.bottom()));
        let mut child = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
        let font = if matches!(self.mode, Mode::Commands | Mode::Themes) { theme::ui(16.0) } else { mono(15.0) };
        if std::mem::take(&mut self.given) {
            let end = egui::text::CCursor::new(self.query.chars().count());
            select(ui.ctx(), egui::text::CCursorRange::one(end));
        }
        let out = TextEdit::singleline(&mut self.query)
            .id(Id::unique("palette-field"))
            .font(font)
            .text_color(TEXT())
            .hint_text(egui::RichText::new(hint).font(theme::ui(16.0)).color(FAINT()))
            .frame(Frame::NONE)
            .margin(egui::Margin::ZERO)
            .align(Align2::LEFT_CENTER)
            .desired_width(inner.width())
            .show(&mut child);
        // Where a question stops making sense.
        if let Some(((text, ..), Err(e))) = &self.read
            && self.mode == Mode::Ask
            && !self.own
            && *text == self.query
            && e.at.end > e.at.start
        {
            let x = |at: usize| out.galley.pos_from_cursor(egui::text::CCursor::new(text.get(..at).map_or(0, |t| t.chars().count()))).left() + out.galley_pos.x;
            let y = out.galley_pos.y + out.galley.size().y + 1.0;
            child.painter().hline(x(e.at.start)..=x(e.at.end), y, Stroke::new(1.0, WARN()));
        }
        if out.response.changed() {
            if self.mode == Mode::Commands && doc.is_some() {
                for (prefix, mode) in [(':', Mode::Goto), ('@', Mode::Symbols), ('#', Mode::Types), ('=', Mode::Ask), ('/', Mode::Files)] {
                    if let Some(rest) = self.query.strip_prefix(prefix) {
                        self.query = rest.to_string();
                        self.set_mode(mode);
                        break;
                    }
                }
                // No command starts with a plus, but many an offset in a report does.
                if self.query.starts_with('+') {
                    self.set_mode(Mode::Goto);
                }
            }
            self.anew();
            // Results follow on the next frame, computed for the new text.
            ui.ctx().request_repaint();
        }
    }

    fn footer(&mut self, ui: &mut Ui, doc: Option<&Doc>, look: &Look) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
        let chosen = || match self.hits.get(self.selected)?.0 {
            At::Nth(n) => offer(doc?, &self.guesses, &self.query, n),
            _ => None,
        };
        let text: &str = match self.mode {
            Mode::Themes => "Enter keeps it, Escape goes back to the one before",
            _ if doc.is_none() => "Open a file to see every command",
            Mode::Commands if doc.is_some_and(|d| !source::files(d).is_empty()) => "Type : for an address, @ for a symbol, # for a type, / for a source file, = to evaluate",
            Mode::Commands => "Type : for an address, @ for a symbol, # for a type or = to evaluate",
            Mode::Prompt => match self.prompt {
                Some(Prompt::Condition(..)) => "Enter keeps the condition. Empty stops every time",
                Some(Prompt::Log(..)) => "Enter logs here and goes on. Empty logs the arguments",
                Some(Prompt::Until) => "Enter runs the program until this is true",
                _ => "Enter skips the call",
            },
            Mode::Ask if self.query.trim().is_empty() => "Evaluate an expression. Backspace returns to commands",
            Mode::Ask if self.hits.is_empty() => "Backspace returns to commands",
            Mode::Ask => "Enter does what is selected",
            Mode::Goto if doc.is_some_and(|d| readings(d, look, &self.query, self.in_code).len() > 1) => "Enter goes there. The arrow keys choose another reading",
            Mode::Goto | Mode::Symbols if !self.query.is_empty() => "Enter goes there",
            Mode::Goto | Mode::Symbols | Mode::Files => "Backspace returns to commands",
            Mode::Types => &chosen().map_or("Backspace returns to commands".into(), |o| match &o.ty {
                Type::Array(_, n) if !o.lib.is_empty() => format!("Enter reads the selection as {} of these", commas(*n as u64)),
                _ => format!("Enter reads the bytes at {:X} this way", o.at),
            }),
        };
        let p = pos2(rect.left() + 18.0, rect.center().y);
        // Whose words are read decides what 420 is, so it is said, and a click changes it.
        let words = self.language(doc, look).map(|l| if self.own { format!("{l} words, 420 is decimal") } else { "hexed's words, 420 is hexadecimal".into() });
        let mut edge = rect.right() - 140.0;
        if let Some(words) = words {
            let (g, tab) = (galley(ui, &words, theme::ui(11.5), DIM(), 260.0), galley(ui, "Tab", theme::ui(10.5), FAINT(), 40.0));
            let r = Rect::from_min_max(pos2(rect.right() - g.size().x - tab.size().x - 32.0, rect.top() + 5.0), pos2(rect.right() - 10.0, rect.bottom() - 5.0));
            let resp = ui.interact(r, Id::unique("palette-words"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.painter().rect_filled(r, 6.0, fade(HOVER(), anim::hover(ui.ctx(), resp.id, resp.hovered())));
            ui.painter().galley(pos2(r.left() + 7.0, p.y - g.size().y / 2.0), g.clone(), DIM());
            ui.painter().galley(pos2(r.left() + 15.0 + g.size().x, p.y - tab.size().y / 2.0), tab, FAINT());
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &words));
            if resp.clicked() {
                (self.own, self.read) = (!self.own, None);
            }
            edge = r.left() - 12.0;
        }
        text_at(ui, p, text, theme::ui(11.5), FAINT(), edge - p.x);
        if !matches!(self.mode, Mode::Goto | Mode::Ask | Mode::Prompt) {
            let n = if self.total > self.hits.len() { format!("{} of {}", commas(self.hits.len() as u64), commas(self.total as u64)) } else { commas(self.total as u64) };
            text_right(ui, pos2(rect.right() - 18.0, p.y), &n, theme::ui(11.5), FAINT());
        }
    }

    fn list(&mut self, ui: &mut Ui, defs: &[Entry], doc: Option<&Doc>) -> Option<usize> {
        let n = self.hits.len();
        let types = self.mode == Mode::Types;
        let tall = if types { TYPE_ROW } else { ROW };
        let rows = n.clamp(if n == 0 { 3 } else { 1 }, if types { 8 } else { MAX_ROWS });
        let height = anim::smooth(ui.ctx(), Id::unique("palette-height"), rows as f32 * tall, 34.0);
        if n == 0 {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
            let (a, b) = match self.mode {
                Mode::Symbols if doc.is_none_or(|d| item_count(d) == 0) => ("No symbols in this file", "Symbols come from PE, ELF and Mach-O files"),
                Mode::Symbols => ("No symbol matches", "Try fewer letters"),
                Mode::Types if doc.is_none_or(|d| type_count(&d.know.types) == 0) => ("No types yet", "They are still being gathered"),
                Mode::Types => ("No type matches", "Write your own under Your types in the Types panel"),
                Mode::Themes => ("No theme matches", "Your own are made in Preferences"),
                Mode::Files if doc.is_none_or(|d| source::files(d).is_empty()) => ("No source files", "They come from the PDB of a program that was built here"),
                Mode::Files => ("No file matches", "Try fewer letters"),
                _ => ("No command matches", "Try another word"),
            };
            ui.painter().text(rect.center() - vec2(0.0, 9.0), Align2::CENTER_CENTER, a, medium(13.0), DIM());
            ui.painter().text(rect.center() + vec2(0.0, 11.0), Align2::CENTER_CENTER, b, theme::ui(12.0), FAINT());
            return None;
        }
        let moved = ui.input(|i| i.pointer.is_moving());
        let mut clicked = None;
        ScrollArea::vertical().id_salt(("palette", self.mode as u8)).max_height(height).min_scrolled_height(height).auto_shrink(false).animated(!anim::reduced()).show_rows(ui, tall, n, |ui, range| {
            let area = ui.max_rect();
            let top = area.top() - range.start as f32 * tall;
            let line = |y: f32| Rect::from_min_size(pos2(area.left() + 8.0, top + y), vec2(area.width() - 16.0, tall));
            let target = self.selected as f32 * tall;
            if std::mem::take(&mut self.scroll_to) {
                ui.scroll_to_rect(line(target), None);
            }
            let (whole, rows_id) = (ui.opacity(), Id::unique(("palette-rows", self.mode as u8)));
            let y = anim::glide(ui.ctx(), Id::unique("palette-marker"), target, 40.0);
            world().here(ui.painter(), Here::Item, line(y), 1.0);
            let shown = range.len();
            for (nth, i) in range.enumerate() {
                let rect = line(i as f32 * tall);
                ui.set_opacity(whole * anim::listed(ui.ctx(), rows_id, nth, shown));
                let resp = ui.interact(rect, Id::unique(("palette-row", i)), Sense::click());
                let title = matches!(self.hits[i].0, At::Title(_));
                if resp.hovered() && moved && !title {
                    self.selected = i;
                    self.chosen = self.label(i, defs, doc);
                }
                if resp.clicked() && !title {
                    clicked = Some(i);
                }
                let on = i == self.selected;
                let (at, marks) = &self.hits[i];
                if let At::Title(title) = at {
                    // Close to its rows, or to the field above if it is the first.
                    let y = if i == 0 { rect.center().y } else { rect.bottom() - 11.0 };
                    text_at(ui, pos2(rect.left() + 12.0, y), title, medium(11.0), FAINT(), rect.width());
                    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, *title));
                    continue;
                }
                let label = match (*at, self.mode) {
                    (At::Name(n), _) => self.names.lines.get(n).map(|l| name_row(ui, rect, l, on)),
                    (At::Nth(n), Mode::Symbols) => doc.and_then(|d| names::symbol(d.image.as_ref()?, n, marks.clone())).map(|l| name_row(ui, rect, &l, on)),
                    (At::Nth(n), Mode::Types) => doc.and_then(|d| Some((d, offer(d, &self.guesses, &self.query, n)?))).map(|(d, o)| type_row(ui, rect, d, &o, marks, on)),
                    (At::Nth(n), Mode::Themes) => self.themes.get(n).map(|t| theme_row(ui, rect, &t.1, marks, on)),
                    (At::Nth(n), _) => defs.get(n).map(|d| command_row(ui, rect, d, marks, on)),
                    (At::Title(_), _) => None,
                }.unwrap_or_default();
                resp.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, on, &label));
            }
        });
        clicked
    }

    /// Things to type, each with what it means. A click types it.
    fn examples(&mut self, ui: &mut Ui, all: &[(&str, &str)], width: f32) {
        let height = anim::smooth(ui.ctx(), Id::unique("palette-height"), all.len() as f32 * 28.0, 34.0);
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let mut p = ui.new_child(UiBuilder::new().max_rect(area));
        p.shrink_clip_rect(area);
        for (code, what) in all {
            let (r, resp) = p.allocate_exact_size(vec2(p.available_width(), 28.0), Sense::click());
            if resp.hovered() {
                p.painter().rect_filled(r.shrink2(vec2(8.0, 0.0)), 7.0, HOVER());
            }
            text_at(&p, pos2(r.left() + 18.0, r.center().y), code, mono(12.5), LINK(), width);
            text_at(&p, pos2(r.left() + 38.0 + width, r.center().y), what, theme::ui(12.5), DIM(), r.width() - width - 58.0);
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{code}: {what}")));
            if resp.clicked() {
                self.query = (*code).into();
                select(p.ctx(), egui::text::CCursorRange::select_all_str(code));
            }
        }
    }

    /// The answer to the question, or what is wrong with it.
    fn answer(&mut self, ui: &mut Ui, doc: Option<&Doc>, look: &Look) {
        let Some(doc) = doc else { return };
        if self.query.trim().is_empty() {
            let all = if self.own { source::say::tries(doc, look.moment) } else { tries(doc, look) };
            let all: Vec<_> = all.iter().map(|(a, b)| (&**a, *b)).collect();
            return self.examples(ui, &all, 230.0);
        }
        if self.own {
            return own_answer(ui, doc, look, &self.query);
        }
        let asking = Asking::new(doc, look);
        let ask = self.understood(doc, look).map_err(|e| e.text);
        let decides = ask.as_ref().is_ok_and(|a| a.decides());
        let result = ask.and_then(|a| asking.value(&a));
        let (area, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::hover());
        let (x, room) = (area.left() + 18.0, area.width() - 36.0);
        let cell = |x: f32, label: &str, value: &str, w: f32| {
            text_at(ui, pos2(x, area.top() + 58.0), label, theme::ui(11.0), FAINT(), w);
            text_at(ui, pos2(x, area.top() + 75.0), value, mono(12.5), DIM(), w);
        };
        let spoken = match result {
            Err(e) => {
                let e = sentence(&e);
                text_at(ui, pos2(x, area.top() + 24.0), &e, theme::ui(13.5), WARN(), room);
                e
            }
            Ok(Value::Nothing) => {
                let e = "There is no answer at this moment";
                text_at(ui, pos2(x, area.top() + 24.0), e, theme::ui(13.5), DIM(), room);
                e.into()
            }
            Ok(Value::Text(t)) => {
                text_at(ui, pos2(x, area.top() + 25.0), &format!("{t:?}"), mono(18.0), TEXT(), room);
                cell(x, "Length", &plural(t.chars().count() as u64, "character", "characters"), room);
                t
            }
            Ok(v @ Value::Number { .. }) if decides => {
                let yes = session::truth(&v);
                verdict(ui, pos2(x, area.center().y), yes);
                if yes { TRUE } else { FALSE }.into()
            }
            Ok(Value::Number { v, bytes }) => {
                let hex = format!("{v:X}");
                text_at(ui, pos2(x, area.top() + 25.0), &hex, mono(22.0), TEXT(), room);
                // Read as a signed number of its own size, if that is another one.
                let bits = bytes.clamp(1, 16) as u32 * 8;
                let negative = v >> (bits - 1) & 1 == 1;
                let signed = (v as i128) << (128 - bits) >> (128 - bits);
                cell(x, "Decimal", &if negative { format!("{v} or {signed}") } else { v.to_string() }, 230.0);
                let va = u64::try_from(v).ok();
                let name = va.filter(|v| *v > 0xFFFF).and_then(|va| asking.ev.name(va));
                cell(x + 244.0, "Leads to", name.as_deref().unwrap_or("nothing with a name"), 170.0);
                let there = va.map_or_else(|| "not an address".into(), |va| lies_there(&asking, va));
                cell(x + 428.0, "There", &there, area.right() - x - 446.0);
                format!("{hex}, {v}, {}", name.unwrap_or(there))
            }
        };
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &spoken));
    }

    /// What the line typed for a command comes to right now.
    fn preview(&mut self, ui: &mut Ui, doc: Option<&Doc>, look: &Look) -> Option<usize> {
        let (doc, prompt) = (doc?, self.prompt.as_ref()?);
        let (area, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::hover());
        let (x, room) = (area.left() + 18.0, area.width() - 36.0);
        let asking = Asking::new(doc, look);
        let empty = self.query.trim().is_empty();
        const THEN: &str = "Understood. It is worked out when the program gets there";
        // Variables have the values of this moment only in the function that it is in.
        let here = |all: &[(Option<u32>, Breakpoint)]| !self.own || look.moment.is_some_and(|m| source::say::within(doc, m, &all[0].1.place));
        // Whether it holds now is what everybody looks for here, so that is large. What is said beside it is small.
        let mut large = None;
        let mut holds = |yes: bool, beside: String| {
            large = Some(yes);
            ("Now", beside, DIM())
        };
        // A calculation holds unless it comes to 0, so the number is said with it.
        let told_by = |yes: bool, number: Option<String>| match number {
            Some(n) if yes => format!("{n} {NOT_ZERO}"),
            Some(_) => ZERO.into(),
            None => String::new(),
        };
        let own = || look.moment.and_then(|m| source::say::answer(doc, m, self.query.trim()));
        let (title, text, color) = match told(doc, look, prompt, &self.query, self.own) {
            Err(_) if empty && *prompt == Prompt::Until => ("", "It is looked at after every step, so this may take a while".into(), DIM()),
            Err(e) => ("", sentence(&e), WARN()),
            Ok(_) => match prompt {
                Prompt::Condition(all) | Prompt::Log(all) if !empty && !here(all) => ("", THEN.into(), DIM()),
                Prompt::Condition(all) if empty => ("", format!("{} every time", if all[0].1.then == Then::Log { "Logs" } else { "Stops" }), DIM()),
                Prompt::Condition(all) => match asking.at(all[0].1.place.clone()).read(&source::say::stored(&self.query, self.own)).map_err(|e| e.text).and_then(|a| Ok((Asking::new(doc, look).value(&a)?, a.decides()))) {
                    Ok((Value::Nothing, _)) => holds(false, NO_ANSWER.into()),
                    Ok((v, decides)) => {
                        let number = if self.own { own().and_then(|a| a.ok()?.number) } else { number_of(&v, decides) };
                        let yes = session::truth(&v);
                        holds(yes, told_by(yes, number))
                    }
                    // The registers it asks for are those of another moment, or of none yet.
                    Err(_) if look.moment.is_none() => ("", THEN.into(), DIM()),
                    Err(e) => ("Now", sentence(&e), DIM()),
                },
                Prompt::Log(..) if empty => ("", "Logs what the function was called with".into(), DIM()),
                Prompt::Log(all) => {
                    let line = asking.at(all[0].1.place.clone()).template(&source::say::log_stored(&self.query, self.own)).map(|t| t.write(&Asking::new(doc, look).here())).unwrap_or_default();
                    ("Now", line, TEXT())
                }
                Prompt::Returned { .. } if empty => ("", "The register for results stays as it is".into(), DIM()),
                Prompt::Returned { .. } => ("", "Goes on behind the call as if it had returned this".into(), DIM()),
                Prompt::Until if self.own => match own() {
                    Some(Ok(a)) => {
                        let yes = a.holds == Ok(true);
                        holds(yes, told_by(yes, a.number))
                    }
                    Some(Err(e)) => ("Now", sentence(&e), DIM()),
                    None => ("", THEN.into(), DIM()),
                },
                Prompt::Until => match asking.read(&self.query).map_err(|e| e.text).and_then(|a| Ok((asking.value(&a)?, a.decides()))) {
                    Ok((Value::Nothing, _)) => holds(false, NO_ANSWER.into()),
                    Ok((v, decides)) => {
                        let yes = session::truth(&v);
                        holds(yes, told_by(yes, number_of(&v, decides)))
                    }
                    Err(e) => ("Now", sentence(&e), DIM()),
                },
            },
        };
        let y = area.center().y;
        let at = if title.is_empty() { x } else { text_at(ui, pos2(x, y), title, theme::ui(11.5), FAINT(), 60.0) + 12.0 };
        let after = large.map_or(at, |yes| verdict(ui, pos2(at, y), yes) + 12.0);
        let rest = |from: f32| (room - (from - x)).max(0.0);
        match text.strip_suffix(NOT_ZERO).filter(|_| large.is_some()) {
            Some(number) => {
                let end = text_at(ui, pos2(after, y), number.trim_end(), mono(13.0), color, rest(after)) + 5.0;
                text_at(ui, pos2(end, y), NOT_ZERO, theme::ui(13.5), color, rest(end));
            }
            None if large.is_some() && text == ZERO => {
                let end = text_at(ui, pos2(after, y), ZERO.trim_end_matches('0').trim_end(), theme::ui(13.5), color, rest(after)) + 5.0;
                text_at(ui, pos2(end, y), "0", mono(13.0), color, rest(end));
            }
            None => _ = text_at(ui, pos2(after, y), &text, theme::ui(13.5), color, rest(after)),
        }
        let word = large.map(|yes| if yes { TRUE } else { FALSE });
        let spoken = word.into_iter().chain([&*text]).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(", ");
        resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &spoken));
        None
    }

    /// The places that a number can mean, each in a row to choose.
    fn read_as(&mut self, ui: &mut Ui, all: &[Reading], actions: &mut Vec<Action>) -> Option<usize> {
        let height = anim::smooth(ui.ctx(), Id::unique("palette-height"), all.len() as f32 * ROW, 34.0);
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let mut p = ui.new_child(UiBuilder::new().max_rect(area));
        p.shrink_clip_rect(area);
        let line = |y: f32| Rect::from_min_size(pos2(area.left() + 8.0, area.top() + y), vec2(area.width() - 16.0, ROW));
        self.selected = self.selected.min(all.len() - 1);
        let y = anim::glide(p.ctx(), Id::unique("palette-marker"), self.selected as f32 * ROW, 40.0);
        world().here(p.painter(), Here::Item, line(y), 1.0);
        let moved = p.input(|i| i.pointer.is_moving());
        for (i, r) in all.iter().enumerate() {
            let rect = line(i as f32 * ROW);
            let resp = p.interact(rect, Id::unique(("palette-reading", i)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.hovered() && moved {
                self.selected = i;
            }
            let on = i == self.selected;
            let (x, y) = (rect.left() + 12.0, rect.center().y);
            let end = text_at(&p, pos2(x, y), &r.what, theme::ui(12.5), DIM(), 170.0);
            let end = text_at(&p, pos2(end + 8.0, y), &format!("{:X}", r.number), mono(14.0), if on { TEXT() } else { mix(DIM(), TEXT(), 0.55) }, 170.0);
            let g = galley(&p, &r.place, mono(12.0), FAINT(), rect.right() - end - 32.0);
            p.painter().galley(pos2(rect.right() - 12.0 - g.size().x, y - g.size().y / 2.0), g, FAINT());
            resp.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, on, format!("{} {:X}", r.what, r.number)));
            if resp.clicked() {
                actions.push(Action::Goto(r.at));
                self.open = false;
            }
        }
        None
    }

    fn goto(&mut self, ui: &mut Ui, doc: Option<&Doc>, look: &Look, actions: &mut Vec<Action>) -> Option<usize> {
        let doc = doc?;
        if self.query.trim().is_empty() {
            let module = doc.image.is_some();
            let from = if module { ("+A85B0", "from where the module begins, or the place you count from") } else { ("+20", "forward from the cursor; -20 goes back") };
            let near = if module { ("$+20", "forward from the cursor; -20 goes back") } else { ("#6720", "offset, in decimal") };
            let first = if doc.live.is_some() { ("[rsp]", "wherever a question leads, such as what a register points to") } else { ("1A40", "offset, in hex; #6720 is decimal") };
            let all = [
                first,
                from,
                near,
                ("va:140001000", "virtual address; va: is optional for large numbers"),
                ("rva:1000", "address relative to the image base"),
                (".text+40", "section or symbol, with an optional distance"),
                ("50%", "part of the way through the file; end is the last byte"),
            ];
            self.examples(ui, &all, 112.0);
            return None;
        }
        let all = readings(doc, look, &self.query, self.in_code);
        if !all.is_empty() {
            return self.read_as(ui, &all, actions);
        }
        let result = evaluate(doc, look, &self.query);
        // A function of a library can be outside of this file.
        let function = if result.is_err() { session::function(doc, look, &self.query) } else { None };
        let height = anim::smooth(ui.ctx(), Id::unique("palette-height"), 96.0, 34.0);
        let (area, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        let p = ui.painter_at(area);
        let x = area.left() + 18.0;
        match result {
            Err(_) if let Some(Ok(f)) = &function => {
                let name = format!("Go to {}", f.really.as_deref().unwrap_or(self.query.trim()));
                text_at(ui, pos2(x, area.top() + 24.0), &name, theme::ui(13.5), TEXT(), area.width() - 36.0);
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    actions.push(lead(doc, look, f.va));
                    self.open = false;
                }
            }
            Err(e) => {
                let e = function.and_then(Result::err).unwrap_or(e);
                let e = if e.is_empty() { "Keep typing".to_string() } else { sentence(&e) };
                text_at(ui, pos2(x, area.top() + 24.0), &e, theme::ui(13.5), WARN(), area.width() - 36.0);
                resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &e));
            }
            Ok(off) => {
                p.text(pos2(x, area.top() + 25.0), Align2::LEFT_CENTER, format!("{off:X}"), mono(22.0), TEXT());
                let b = doc.buffer.view().slice(off..off + 8);
                let hex: String = b.iter().map(|b| format!("{b:02X} ")).collect();
                p.text(pos2(area.right() - 18.0, area.top() + 25.0), Align2::RIGHT_CENTER, hex.trim(), mono(12.5), DIM());
                let cell = |x: f32, label: &str, value: &str, w: f32| {
                    text_at(ui, pos2(x, area.top() + 58.0), label, theme::ui(11.0), FAINT(), w);
                    text_at(ui, pos2(x, area.top() + 75.0), value, mono(12.5), DIM(), w);
                };
                let img = doc.image.as_ref();
                let va = img.and_then(|i| i.offset_to_va(off));
                let sec = img.and_then(|i| i.section_at(off));
                let near = va.and_then(|va| img?.locate(va));
                cell(x, "Section", sec.map_or("none", |s| &s.name), 110.0);
                cell(x + 122.0, "Virtual address", &va.map_or("none".into(), |v| format!("{v:X}")), 130.0);
                cell(x + 264.0, "Nearest symbol", near.as_deref().unwrap_or("none"), area.right() - x - 282.0);
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("Go to {off:X}")));
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    actions.push(Action::Goto(off));
                    self.open = false;
                }
            }
        }
        None
    }
}

/// One of several places that a number can mean in "Go to".
struct Reading {
    /// `Offset`, `Address`, or `In game.exe`.
    what: String,
    number: u64,
    /// Position in the document.
    at: u64,
    /// Section and nearest name.
    place: String,
}

/// Go to a place as the program counts, or the file if none runs. If it is not in this document it is in the memory
/// of the program.
pub(super) fn lead(doc: &Doc, look: &Look, va: u64) -> Action {
    offset_of(doc, &Asking::new(doc, look), va).map_or(Action::GotoAddress(va), Action::Goto)
}

/// The place that a text is the address of, where it looks like one, or that has this name in the running program.
/// In several ways of reading it "Go to" lets one choose.
fn address(doc: &Doc, look: &Look, text: &str) -> Option<Name> {
    let q = text.trim();
    if qualified(q).is_some() {
        // Without a program it is among the symbols.
        let f = session::function(doc, look, q)?.ok().filter(|_| !look.on(doc).modules.is_empty())?;
        let kind = f.really.unwrap_or_else(|| "in the running program".into());
        return Some(Name { name: format!("Go to {q}"), icon: ph::ARROW_BEND_DOWN_RIGHT, kind, leads: Leads::To(lead(doc, look, f.va)), ..Default::default() });
    }
    let looks = q.starts_with(|c: char| c.is_ascii_digit()) || q.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("va:"));
    let at = looks.then(|| evaluate(doc, look, q).ok()).flatten()?;
    let ways = readings(doc, look, q, false).len();
    let name = format!("Go to {}", if q.chars().all(|c| c.is_ascii_hexdigit()) { q.to_uppercase() } else { q.into() });
    let (leads, kind) = if ways > 1 { (Leads::On(Mode::Goto, q.into()), format!("can be read in {ways} ways")) } else { (Leads::To(Action::Goto(at)), String::new()) };
    Some(Name { name, icon: ph::ARROW_BEND_DOWN_RIGHT, kind, leads, ..Default::default() })
}

/// What a number by itself can mean, if that is more than one place with bytes. First what `evaluate` makes of it,
/// unless something speaks for an address: the disassembly draws only the end of one, and whoever types just that
/// has read it there. So does a function or a name at the address, or that somebody is in the code, as `code` says.
fn readings(doc: &Doc, look: &Look, query: &str, code: bool) -> Vec<Reading> {
    let q = query.trim();
    let Some(n) = expr::number(q).filter(|_| !q.starts_with(['#', '+', '-'])) else { return vec![] };
    let (img, asking) = (doc.image.as_deref(), Asking::new(doc, look));
    // Letters can be a name as well, which then counts.
    let named = img.and_then(|i| i.resolve(q)).is_some() || asking.read(q).ok().and_then(|a| asking.value(&a).ok()).is_some_and(|v| !matches!(v, Value::Number { v, .. } if v == n as u128));
    let Some(img) = img.filter(|_| !named) else { return vec![] };
    let live = doc.live.is_some();
    let mut all: Vec<Reading> = vec![];
    let mut add = |what: String, number: u64, at: Option<u64>| {
        let Some(at) = at.filter(|&o| o < doc.len() && !all.iter().any(|r| r.at == o)) else { return };
        let near = img.offset_to_va(at).and_then(|va| img.locate(va));
        let place = img.section_at(at).map(|s| s.name.clone()).into_iter().chain(near).collect::<Vec<_>>().join(", ");
        all.push(Reading { what, number, at, place });
    };
    let first = evaluate(doc, look, q).ok();
    let address = |va: u64| offset_of(doc, &asking, va);
    add(if first == Some(n) { "Offset" } else { "Address" }.into(), n, first);
    if !live {
        add("Address".into(), n, address(n.wrapping_add(asking.ev.slide)));
    }
    // The module that one is in, or on the stack and the heap the one whose code is shown.
    let within = [doc.view.cursor, doc.code()].into_iter().filter_map(|o| doc.va(o));
    let module = if live {
        within.clone().find_map(|va| asking.ev.modules.iter().find(|m| va.checked_sub(m.base).is_some_and(|d| d < m.size))).map(|m| (format!("In {}", m.name), m.base..m.base.saturating_add(m.size)))
    } else {
        let start = links::module::base(&doc.env(), doc.view.cursor).or_else(|| links::module::base(&doc.env(), doc.code())).unwrap_or(img.base);
        img.span().map(|s| ("Address".into(), start..s.end))
    };
    // The place whose address is drawn exactly as this was typed.
    let mut drawn = None;
    if let Some((what, range)) = module {
        let slide = asking.ev.slide;
        let mut one = |va: u64| if range.contains(&va) { add(what.clone(), va, address(va.wrapping_add(slide))) };
        one(range.start.wrapping_add(n));
        // As the listing draws it: only the last digits, with those before them left out.
        let digits = super::dock::digits(doc, &asking.ev);
        let shown = digits.max(format!("{n:X}").len()) as u32 * 4;
        if shown < 64 {
            let end = (range.start >> shown << shown) | n;
            let end = if end < range.start { end.wrapping_add(1 << shown) } else { end };
            one(end);
            drawn = Some(end).filter(|va| q.len() == digits && range.contains(va)).and_then(|va| address(va.wrapping_add(slide)));
        }
    }
    let speaks = |r: &Reading| {
        let va = img.offset_to_va(r.at);
        match r.what != "Offset" {
            true if drawn == Some(r.at) && va.and_then(|va| img.section_of(va)).is_some_and(|s| s.exec) => 3,
            true if va.is_some_and(|va| img.name_at(va).is_some() || doc.know.starts.binary_search(&va).is_ok()) => 2,
            true if code => 1,
            _ => 0,
        }
    };
    all.sort_by_key(|r| -speaks(r));
    all.truncate(3);
    if all.len() < 2 && first.is_some() { vec![] } else { all }
}

/// A line in the list of commands.
struct Entry {
    name: String,
    icon: &'static str,
    keys: String,
    act: Action,
    /// Other words it is found by.
    also: &'static [&'static str],
    /// Belongs under "At this stop".
    here: bool,
    /// Why it cannot be used now.
    state: Result<(), &'static str>,
}

impl Entry {
    fn new(name: impl Into<String>, icon: &'static str, act: Action) -> Self {
        Self { name: name.into(), icon, keys: String::new(), act, also: &[], here: false, state: Ok(()) }
    }
}

/// The table of commands, what can be done with panes, views without a command, saved layouts, places to go to,
/// and what is worth doing at this stop.
fn available(doc: Option<&Doc>, layouts: &[String], look: &Look, attached: bool) -> Vec<Entry> {
    let program = look.now.is_some();
    let listed = doc.is_some_and(|d| d.search.refs.as_ref().is_some_and(|r| r.1.iter().any(|x| x.code)));
    let makes_sense = |cmd: Cmd| match cmd {
        Cmd::Palette | Cmd::AllowOnce | Cmd::Deny => false,
        Cmd::WhyStopped => look.phase == super::look::Phase::Stopped,
        Cmd::FullLight => super::theme::background() == Some(super::themes::lantern::KEY),
        Cmd::StopAtAll | Cmd::LogAll => listed,
        Cmd::ToggleLeft | Cmd::ToggleRight => doc.is_some() || program,
        _ => program || !commands::needs_program(cmd),
    };
    let table = commands::all().into_iter().filter(|d| (d.global || doc.is_some()) && makes_sense(d.cmd));
    let mut v: Vec<Entry> = table.map(|d| Entry { keys: d.keys(), also: d.also(), state: commands::possible(d.cmd, look, attached), ..Entry::new(commands::switch(d.cmd, look.learn.on, look.now.map(|v| &**v), doc.is_some_and(|d| d.live.is_some())).map_or(d.name, Into::into), d.icon, Action::Run(d.cmd)) }).collect();
    // Whoever asks to see a panel does not want it to be put away because it is there.
    for e in &mut v {
        if let Action::Run(Cmd::Show(p)) = e.act {
            e.act = Action::Reveal(p.into());
        }
    }
    if look.looks() {
        // The same key only stops looking here, and there is nothing else to let go of.
        v.retain(|e| !matches!(e.act, Action::Run(Cmd::DebugDetach)));
        v.iter_mut().filter(|e| matches!(e.act, Action::Run(Cmd::DebugStop))).for_each(|e| (e.name, e.icon) = ("Debug: stop looking".into(), ph::EYE_SLASH));
    }
    if look.looks_here(doc) {
        // It runs already, and only another file could be started.
        v.iter_mut().filter(|e| matches!(e.act, Action::Run(Cmd::DebugRun))).for_each(|e| e.state = Err(commands::NEEDS));
    }
    if doc.is_none() && !program {
        return v;
    }
    v.extend(Do::ALL.map(|d| Entry { keys: d.keys().as_ref().map(commands::keys).unwrap_or_default(), also: d.also(), ..Entry::new(d.label(), d.icon(), Action::Panes(d)) }));
    // Those with a command of their own are in the table.
    let twice = [View::Pseudo, View::Classes, View::Assistant];
    let views = View::ALL.into_iter().filter(|v| !panes::SIDE.contains(v) && !twice.contains(v) && if v.kind() == panes::Kind::Debug { program } else { doc.is_some() });
    let state = |v: View| if v.kind() == panes::Kind::Debug { super::views::of_program(v, look.now.map(|n| &**n)) } else { Ok(()) };
    v.extend(views.map(|v| Entry { state: state(v), ..Entry::new(format!("Show {}", v.label().to_lowercase()), v.icon(), Action::Reveal(v)) }));
    v.extend(doc.map_or(&[][..], trail::landmarks).iter().map(|(name, at)| Entry::new(name, ph::ARROW_ELBOW_DOWN_RIGHT, Action::Goto(*at))));
    v.extend(layouts.iter().map(|n| Entry::new(format!("Layout: {n}"), ph::BOOKMARK_SIMPLE, Action::Layout(n.clone()))));
    v.extend(layouts.iter().map(|n| Entry::new(format!("Remove layout: {n}"), ph::TRASH, Action::Unsave(n.clone()))));
    if let Some(m) = look.moment.filter(|_| look.phase == super::look::Phase::Stopped) {
        let past = m.when != When::Now;
        let back = past.then(|| Entry { keys: "Esc".into(), ..Entry::new("Back to now", ph::FAST_FORWARD, Action::Look(When::Now)) });
        let chips = doc.map(|d| offers::now(&look.on(d), look.story)).unwrap_or_default().into_iter().map(|c| Entry::new(c.label, ph::LIGHTBULB, c.act));
        v.extend(back.into_iter().chain(chips).take(4).map(|e| Entry { here: true, ..e }));
    }
    v
}

/// The source files of the program, the user's own first.
fn files(doc: &Doc) -> Vec<Entry> {
    let one = |f: &String| {
        let (folder, name) = f.rsplit_once(['/', '\\']).unwrap_or(("", f));
        // Many a project has several files of one name.
        let keys = source::name_of(folder).into();
        Entry { keys, ..Entry::new(name, ph::FILE_CODE, Action::Line { file: f.clone(), line: 1 }) }
    };
    source::files(doc).iter().map(one).collect()
}

/// A file and the line in `main.cpp:42`.
fn numbered(query: &str) -> (&str, Option<u32>) {
    match query.rsplit_once(':') {
        Some((file, line)) if line.trim().chars().all(|c| c.is_ascii_digit()) => (file, line.trim().parse().ok()),
        _ => (query, None),
    }
}

/// What can be done with a question in the program's words. What the engine cannot be asked yet can
/// still be shown and kept.
fn own_deeds(doc: &Doc, look: &Look, typed: &str) -> Vec<Entry> {
    let asking = Asking::new(doc, look);
    let (typed, mut v) = (typed.trim(), vec![]);
    let answer = look.moment.and_then(|m| source::say::answer(doc, m, typed));
    let stored = source::say::stored(typed, true);
    let ask = asking.place().filter(|at| source::say::wrong(doc, at, typed, false).is_none()).and_then(|_| asking.read(&stored).ok());
    if !matches!(answer, Some(Ok(_))) && ask.is_none() {
        return v;
    }
    let at = answer.and_then(Result::ok);
    if let Some(a) = &at {
        v.extend(a.leads.map(|va| Entry::new("Go where it points", ph::ARROW_BEND_DOWN_RIGHT, Action::GotoAddress(va))));
        v.extend(a.at.map(|(va, _)| Entry::new("Go to its bytes", ph::CROSSHAIR_SIMPLE, Action::GotoAddress(va))));
    }
    v.push(Entry::new("Watch this value", ph::BINOCULARS, Action::Keep(stored.clone())));
    let truth = at.as_ref().is_none_or(|a| a.holds.is_ok());
    // Nothing stops a program that is only looked at.
    let stops = |p: &Place| !look.now.is_some_and(|v| v.only_looks_at(p));
    if let Some(ask) = ask.filter(|_| truth) {
        if let Some((place, Trigger::Execute, _)) = session::stop_here(doc, look, doc.focus()).filter(|s| stops(&s.0)) {
            let condition = session::bare(&stored).to_string();
            v.push(Entry::new("Stop here when it is true", ph::FUNNEL_SIMPLE, Action::SetPoint(None, None, Breakpoint { condition, ..Breakpoint::at(place) })));
        }
        if commands::possible(Cmd::RunUntil, look, false).is_ok() {
            v.push(Entry::new("Run until it is true", ph::HOURGLASS, Action::Debug(Command::RunUntil(ask))));
        }
    }
    if let Some((va, size)) = at.and_then(|a| a.at)
        && let Some(view) = look.now.filter(|v| v.debugged())
    {
        v.push(Entry::new("Stop when it is written", ph::PENCIL_SIMPLE_LINE, Action::Stop { places: vec![(view.place(va), session::watch(true, va, size))], then: Then::Stop }));
    }
    v
}

/// What a question comes to, if that is a number and says more than yes or no.
fn number_of(v: &Value, decides: bool) -> Option<String> {
    if let Value::Number { v, .. } = v && !decides { Some(format!("{v:X}")) } else { None }
}

/// Yes or no, as the main thing where it stands. Returns where it ends.
fn verdict(ui: &Ui, at: egui::Pos2, yes: bool) -> f32 {
    text_at(ui, at, if yes { TRUE } else { FALSE }, medium(23.0), TEXT(), 120.0)
}

/// The answer to a question in the program's words.
fn own_answer(ui: &mut Ui, doc: &Doc, look: &Look, typed: &str) {
    let (area, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::hover());
    let (x, room) = (area.left() + 18.0, area.width() - 36.0);
    let cell = |x: f32, label: &str, value: &str, w: f32| {
        text_at(ui, pos2(x, area.top() + 58.0), label, theme::ui(11.0), FAINT(), w);
        text_at(ui, pos2(x, area.top() + 75.0), value, mono(12.5), DIM(), w);
    };
    let say = |text: &str, color| {
        text_at(ui, pos2(x, area.top() + 24.0), text, theme::ui(13.5), color, room);
        text.to_string()
    };
    let wrong = || Asking::new(doc, look).place().and_then(|at| source::say::wrong(doc, at, typed, false));
    let spoken = match look.moment.and_then(|m| source::say::answer(doc, m, typed)) {
        Some(Ok(a)) if a.decides => {
            let yes = a.holds == Ok(true);
            verdict(ui, pos2(x, area.center().y), yes);
            if yes { TRUE } else { FALSE }.into()
        }
        Some(Ok(a)) => {
            text_at(ui, pos2(x, area.top() + 25.0), a.text.as_deref().unwrap_or("Has no short form, watch it to look into it"), if a.text.is_some() { mono(18.0) } else { theme::ui(13.5) }, if a.text.is_some() { TEXT() } else { DIM() }, room);
            if !a.ty.is_empty() {
                cell(x, "Type", &a.ty, 230.0);
            }
            if let Some((va, _)) = a.at {
                cell(x + 244.0, "Lies at", &format!("{va:X}"), 170.0);
            }
            a.text.unwrap_or(a.ty)
        }
        Some(Err(e)) => say(&sentence(&e), WARN()),
        None => match wrong() {
            Some(e) => say(&sentence(&e), WARN()),
            None => say("Understood. It has a value when the program gets there", DIM()),
        },
    };
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &spoken));
}

/// What can be done with a question.
fn deeds(doc: &Doc, look: &Look, typed: &str, ask: &Ask) -> Vec<Entry> {
    let asking = Asking::new(doc, look);
    let value = asking.value(ask);
    let mut v = vec![];
    // An offset without a name in front would mean something else elsewhere.
    let typed = if typed.trim_start().starts_with('+') { ask.text() } else { typed.trim().to_string() };
    if let Ok(Value::Number { v: to, .. }) = value
        && let Ok(va) = u64::try_from(to)
        && offset_of(doc, &asking, va).is_some()
    {
        v.push(Entry::new("Go there", ph::ARROW_BEND_DOWN_RIGHT, Action::GotoAddress(va)));
    }
    v.push(Entry::new("Watch this value", ph::BINOCULARS, Action::Keep(typed.clone())));
    let bare = session::bare(&typed).to_string();
    // Nothing stops a program that is only looked at.
    let stops = |p: &Place| !look.now.is_some_and(|v| v.only_looks_at(p));
    if !matches!(value, Ok(Value::Text(_)))
        && let Some((place, Trigger::Execute, _)) = session::stop_here(doc, look, doc.focus()).filter(|s| stops(&s.0))
    {
        v.push(Entry::new("Stop here when it is true", ph::FUNNEL_SIMPLE, Action::SetPoint(None, None, Breakpoint { condition: bare, ..Breakpoint::at(place) })));
    }
    if commands::possible(Cmd::RunUntil, look, false).is_ok() && !matches!(value, Ok(Value::Text(_))) {
        v.push(Entry::new("Run until it is true", ph::HOURGLASS, Action::Debug(Command::RunUntil(ask.clone()))));
    }
    if let Some(places) = session::changes(&asking, ask, look).filter(|all| all.iter().all(|p| stops(&p.0))) {
        v.push(Entry::new("Stop when it is written", ph::PENCIL_SIMPLE_LINE, Action::Stop { places, then: Then::Stop }));
    }
    v
}

/// Three questions to begin with, from this file.
fn tries(doc: &Doc, look: &Look) -> Vec<(String, &'static str)> {
    let asking = Asking::new(doc, look);
    let simple = |n: &str| n.starts_with(|c: char| c.is_alphabetic() || c == '_') && n.chars().all(|c| c.is_alphanumeric() || c == '_') && u64::from_str_radix(n, 16).is_err();
    let image = doc.image.as_deref();
    let data = |va: u64| image.and_then(|i| i.section_of(va)).is_some_and(|s| !s.exec);
    // Names that somebody chose, not those that only repeat an address.
    let chosen = |s: &crate::re::image::Symbol| !s.name.rsplit_once('_').is_some_and(|(_, n)| n.len() > 5 && u64::from_str_radix(n, 16).is_ok());
    let known = |s: &&crate::re::image::Symbol| simple(&s.name) && chosen(s) && s.name.len() < 20 && s.kind != SymbolKind::Import && asking.read(&s.name).is_ok();
    // There may be very many names, and any will do.
    let named = |code: bool| image.and_then(|i| i.symbols.iter().take(5_000).find(|s| data(s.va) != code && known(s)));
    let mut out = vec![];
    if look.moment.is_some() {
        out.push(if asking.ev.bits() == 64 { ("[rsp]".into(), "what the stack pointer points to") } else { ("[esp]".into(), "what the stack pointer points to") });
    }
    if let Some(s) = named(false) {
        out.push((format!("dword [{}]", s.name), "the number that is there"));
    }
    if let Some(s) = named(true) {
        out.push((format!("{} + 10", s.name), "a place counted from a name"));
    }
    let field = doc.know.types.libs.iter().flat_map(|l| &l.defs).take(5_000).find_map(|d| match &d.kind {
        Kind::Struct(f) if simple(&d.name) => f.iter().find(|f| simple(&f.name)).map(|f| format!("{}.{}", d.name, f.name)),
        _ => None,
    });
    if let Some(f) = field.filter(|_| look.moment.is_some()) {
        out.push((format!("{}:{f}", if asking.ev.bits() == 64 { "rcx" } else { "ecx" }), "a field of what a register points to"));
    }
    out.push(("text(arg(1))".into(), "the text a function was called with, for a condition"));
    out.push(("+1000".into(), "counted from where the module begins"));
    out.push(("0n4096 * 3".into(), "numbers are hexadecimal, 0n is decimal"));
    out.truncate(3);
    out
}

/// A text, or else the first bytes.
fn lies_there(asking: &Asking, va: u64) -> String {
    let read = |va: u64, out: &mut [u8]| crate::core::ask::Scope::read(&asking.here(), va, out);
    if let Some((t, more)) = moment::text(&read, va, 64).filter(|t| t.0.chars().count() > 2) {
        return format!("{t:?}{}", if more { "…" } else { "" });
    }
    let mut b = [0; 8];
    let n = read(va, &mut b);
    if n == 0 { "nothing readable".into() } else { b[..n].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ") }
}

/// Where an address of the program is in the document.
fn offset_of(doc: &Doc, asking: &Asking, va: u64) -> Option<u64> {
    let va = va.wrapping_sub(asking.ev.slide);
    match &doc.live {
        Some(l) => l.layout.offset(va),
        None => doc.image.as_ref()?.va_to_offset(va),
    }
}

/// What the line typed for a command makes it do, or what is wrong with it.
fn told(doc: &Doc, look: &Look, prompt: &Prompt, typed: &str, own: bool) -> Result<Vec<Action>, String> {
    let asking = Asking::new(doc, look);
    let typed = typed.trim();
    if own
        && !typed.is_empty()
        && let Prompt::Condition(all) | Prompt::Log(all) = prompt
        && let Some(e) = source::say::wrong(doc, &all[0].1.place, typed, matches!(prompt, Prompt::Log(_)))
    {
        return Err(e);
    }
    match prompt {
        Prompt::Condition(all) => {
            let condition = if typed.is_empty() { String::new() } else { asking.at(all[0].1.place.clone()).lasting(&source::say::stored(typed, own)).map_err(|e| e.text)?.0 };
            Ok(all.iter().map(|(id, b)| Action::SetPoint(*id, Some(b.clone()), Breakpoint { condition: condition.clone(), ..b.clone() })).collect())
        }
        Prompt::Log(all) => {
            let log = source::say::log_stored(typed, own);
            asking.at(all[0].1.place.clone()).template(&log).map_err(|e| e.text)?;
            Ok(all.iter().map(|(id, b)| Action::SetPoint(*id, Some(b.clone()), Breakpoint { log: log.clone(), ..b.clone() })).collect())
        }
        Prompt::Returned { pops } => {
            let (value, taken) = typed.split_once(',').map_or((typed, None), |(v, t)| (v, Some(t)));
            let number = |t: &str| match asking.read(t).map_err(|e| e.text).and_then(|a| asking.value(&a))? {
                Value::Number { v, .. } => u64::try_from(v).map_err(|_| "That is too large for a register".to_string()),
                _ => Err("That is not a number".to_string()),
            };
            let value = if value.trim().is_empty() { None } else { Some(number(value)?) };
            let pops = match (pops, taken) {
                (_, Some(t)) => Some(u16::try_from(number(t)?).map_err(|_| "That is too much for arguments".to_string())?),
                (Some(p), None) => Some(*p),
                (None, None) => return Err("Nobody knows how many bytes of arguments it takes off the stack. Add them after a comma, such as 0, 8".into()),
            };
            Ok(vec![Action::Debug(Command::Skip { value, pops })])
        }
        Prompt::Until if typed.is_empty() => Err("Type what has to be true first".into()),
        Prompt::Until => {
            const TEXT: &str = "A text is neither true nor false. Compare it with something";
            let said = if own {
                if let Some(e) = asking.place().and_then(|at| source::say::wrong(doc, at, typed, false)) {
                    return Err(e);
                }
                if let Some(Ok(a)) = look.moment.and_then(|m| source::say::answer(doc, m, typed)) {
                    a.holds?;
                }
                source::say::stored(typed, true)
            } else {
                typed.to_string()
            };
            let ask = asking.read(&said).map_err(|e| e.text)?;
            if matches!(asking.value(&ask), Ok(Value::Text(_))) { Err(TEXT.into()) } else { Ok(vec![Action::Debug(Command::RunUntil(ask))]) }
        }
    }
}

/// Where "Go to" leads. In a program's memory any question may be asked. The older grammar has what
/// questions have no words for: `%`, `$`, `end`, sections and distances from the cursor.
fn evaluate(doc: &Doc, look: &Look, query: &str) -> Result<u64, String> {
    let img = doc.image.as_ref();
    let asking = Asking::new(doc, look);
    let q = query.trim();
    let mut better = None;
    // Counted from the module, as such offsets are written down everywhere.
    if q.starts_with('+') && asking.base().is_some() || doc.live.is_some() && !q.starts_with('-') {
        match asking.read(q) {
            Ok(a) => match asking.value(&a) {
                Ok(Value::Number { v, .. }) => {
                    if let Some(o) = u64::try_from(v).ok().and_then(|va| offset_of(doc, &asking, va)) {
                        return Ok(o);
                    }
                    better = Some(format!("{v:X} {}", if doc.live.is_some() { "is not readable memory" } else { "is not backed by file data" }));
                }
                Ok(_) => better = Some("that is not an address".into()),
                Err(e) => better = Some(e),
            },
            // Of the two grammars, the one that knows brackets says what is wrong with them.
            Err(e) if q.contains(['[', '(', ':']) => better = Some(e.text),
            Err(_) => {}
        }
        if q.starts_with('+') {
            return Err(better.unwrap_or_default());
        }
    }
    let old = expr::eval(
        query,
        &expr::Context {
            cursor: doc.view.cursor,
            len: doc.len(),
            resolve: &|n| img?.resolve(n),
            va_to_offset: &|v| img?.va_to_offset(v),
            rva_to_offset: &|v| img.and_then(|i| i.va_to_offset(i.base.checked_add(v)?)),
            addresses: doc.live.is_some(),
        },
    );
    old.map_err(|e| better.unwrap_or(e))
}

fn sentence(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// For words that follow others.
fn small_first(s: &str) -> String {
    let mut c = s.chars();
    // Not a name such as `hexed`, and not an abbreviation.
    c.next().map_or(String::new(), |f| f.to_lowercase().chain(c).collect())
}

/// Text with the matched characters lit. Returns the right edge.
fn marked(ui: &Ui, pos: egui::Pos2, text: &str, marks: &[usize], font: egui::FontId, color: Color32, width: f32) -> f32 {
    let mut job = LayoutJob::default();
    let mut run = String::new();
    let mut lit = false;
    let mut flush = |run: &mut String, lit: bool| {
        if !run.is_empty() {
            job.append(run, 0.0, TextFormat::simple(font.clone(), if lit { HERE() } else { color }));
            run.clear();
        }
    };
    for (i, c) in text.chars().enumerate() {
        let hit = marks.binary_search(&i).is_ok();
        if hit != lit {
            flush(&mut run, lit);
            lit = hit;
        }
        run.push(c);
    }
    flush(&mut run, lit);
    job.wrap = TextWrapping::truncate_at_width(width.max(0.0));
    let g: Arc<egui::Galley> = ui.painter().layout_job(job);
    let w = g.size().x;
    ui.painter().galley(pos2(pos.x, pos.y - g.size().y / 2.0), g, color);
    pos.x + w
}

fn command_row(ui: &Ui, rect: Rect, d: &Entry, marks: &[usize], on: bool) -> String {
    let y = rect.center().y;
    let off = d.state.is_err();
    ui.painter().text(pos2(rect.left() + 12.0, y), Align2::LEFT_CENTER, d.icon, theme::icon(16.0), if off { mix(FAINT(), RAISED(), 0.4) } else if on { LINK() } else { FAINT() });
    // What stands in the way is worth more than the key that does not work.
    let right = d.state.err().unwrap_or(&d.keys);
    let edge = if right.is_empty() { rect.right() } else { text_right(ui, pos2(rect.right() - 12.0, y), right, theme::ui(12.0), if on { DIM() } else { FAINT() }) };
    let x = rect.left() + 40.0;
    marked(ui, pos2(x, y), &d.name, marks, theme::ui(13.5), if off { FAINT() } else if on { TEXT() } else { mix(DIM(), TEXT(), 0.55) }, edge - x - 12.0);
    d.name.clone()
}

/// The name in its own letters, and a sample of its colours.
fn theme_row(ui: &Ui, rect: Rect, s: &Skin, marks: &[usize], on: bool) -> String {
    let y = rect.center().y;
    let font = theme::with(s, || {
        let sample = Rect::from_min_size(pos2(rect.right() - 84.0, y - 9.0), vec2(72.0, 18.0));
        ui.painter().rect(sample, 5.0, BG(), Stroke::new(1.0, LINE_STRONG()), StrokeKind::Inside);
        for (i, c) in [TEXT(), DIM(), A0(), A1()].into_iter().enumerate() {
            ui.painter().circle_filled(pos2(sample.left() + 12.0 + i as f32 * 16.0, y), 4.0, c);
        }
        medium(13.5)
    });
    marked(ui, pos2(rect.left() + 12.0, y), &s.name, marks, font, if on { TEXT() } else { mix(DIM(), TEXT(), 0.55) }, rect.width() - 110.0);
    s.name.clone()
}

fn place(offset: Option<u64>) -> String {
    offset.map_or("not in file".into(), |o| format!("{o:X}"))
}

fn name_row(ui: &Ui, rect: Rect, n: &Name, on: bool) -> String {
    let y = rect.center().y;
    ui.painter().text(pos2(rect.left() + 12.0, y), Align2::LEFT_CENTER, n.icon, theme::icon(15.0), if on { LINK() } else { FAINT() });
    let mut edge = rect.right() - 12.0;
    if !n.place.is_empty() {
        // Below each other, whatever the places are.
        edge = (text_right(ui, pos2(edge, y), &n.place, mono(12.0), if on { DIM() } else { FAINT() }) - 12.0).min(rect.right() - 96.0);
    }
    if !n.kind.is_empty() {
        let g = galley(ui, &n.kind, theme::ui(12.0), FAINT(), 130.0);
        edge -= g.size().x;
        ui.painter().galley(pos2(edge, y - g.size().y / 2.0), g, FAINT());
        edge -= 12.0;
    }
    let x = rect.left() + 40.0;
    marked(ui, pos2(x, y), &n.name, &n.marks, if n.mono { mono(12.5) } else { theme::ui(13.5) }, if on { TEXT() } else { mix(DIM(), TEXT(), 0.55) }, edge - x);
    n.name.clone()
}

/// Name, size and library, with the bytes read as this type below.
fn type_row(ui: &Ui, rect: Rect, doc: &Doc, o: &Offer, marks: &[usize], on: bool) -> String {
    let (a, b) = (rect.top() + 15.0, rect.top() + 32.0);
    let (l, r) = (rect.left() + 12.0, rect.right() - 12.0);
    ui.painter().text(pos2(l, a), Align2::LEFT_CENTER, if o.guess.is_some() { ph::LIGHTBULB } else { ph::SHAPES }, theme::icon(15.0), if on { LINK() } else { FAINT() });
    let mut bytes = plural(o.size, "byte", "bytes");
    if o.at != doc.selected().start {
        bytes += &format!(" at {:X}", o.at);
    }
    let edge = text_right(ui, pos2(r, a), &if o.lib.is_empty() { bytes } else { format!("{}, {bytes}", o.lib) }, theme::ui(11.5), if on { DIM() } else { FAINT() });
    let x = rect.left() + 40.0;
    marked(ui, pos2(x, a), &o.name, marks, mono(12.5), if on { TEXT() } else { mix(DIM(), TEXT(), 0.55) }, edge - x - 12.0);
    let mut below = String::new();
    if let Some(g) = &o.guess {
        below = origin(g);
        let g = galley(ui, &below, theme::ui(11.0), if on { DIM() } else { FAINT() }, (r - x) * 0.55);
        let w = g.size().x;
        ui.painter().galley(pos2(r - w, b - g.size().y / 2.0), g, FAINT());
        text_at(ui, pos2(x, b), &read::value(&doc.env(), &o.ty, o.at), mono(11.0), FAINT(), r - w - x - 12.0);
    } else {
        text_at(ui, pos2(x, b), &read::value(&doc.env(), &o.ty, o.at), mono(11.0), if on { DIM() } else { FAINT() }, r - x);
    }
    if below.is_empty() { o.name.clone() } else { format!("{}. {below}", o.name) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best<'a>(q: &str, items: &[&'a str]) -> Vec<&'a str> {
        let mut v: Vec<_> = items.iter().filter_map(|t| fuzzy(q, t).map(|s| (s.0, *t))).collect();
        v.sort_by_key(|x| -x.0);
        v.into_iter().map(|x| x.1).collect()
    }

    #[test]
    fn ranking() {
        assert_eq!(best("save", &["Undo save", "Save as…", "Save"]), ["Save", "Save as…", "Undo save"]);
        assert_eq!(best("ns", &["Show structure", "Next symbol"])[0], "Next symbol");
        assert_eq!(best("zzz", &["Save"]), Vec::<&str>::new());
        assert_eq!(fuzzy("gta", "Go to address…").unwrap().1, [0, 3, 6]);
        assert_eq!(fuzzy("wf", "CreateWaitFile").unwrap().1, [6, 10]);
    }

    #[test]
    fn scoring_a_large_symbol_table_is_quick() {
        let names: Vec<String> = (0..100_000).map(|i| format!("core::fmt::Formatter::write_{i}_impl")).collect();
        let t = std::time::Instant::now();
        let n = names.par_iter().filter(|n| fuzzy("fwimpl", n).is_some()).count();
        assert_eq!(n, 100_000);
        println!("scored 100,000 names in {:?}", t.elapsed());
        assert!(t.elapsed().as_millis() < 1500, "{:?}", t.elapsed());
    }

    #[test]
    fn without_a_file_only_global_commands_are_offered() {
        let v = available(None, &["Mine".into()], &Look::empty(), false);
        let global: Vec<Cmd> = commands::all().into_iter().filter(|d| d.global).map(|d| d.cmd).collect();
        assert!(!v.is_empty() && v.iter().all(|d| matches!(d.act, Action::Run(c) if global.contains(&c))));
        let runs = |cmd: Cmd| v.iter().any(|d| matches!(d.act, Action::Run(c) if c == cmd));
        // Nor is there a side panel to toggle.
        assert!(runs(Cmd::Open) && runs(Cmd::DebugAttach) && !runs(Cmd::Save) && !runs(Cmd::ToggleLeft) && !runs(Cmd::ToggleRight));
        // The views of a program that runs can be moved without any file.
        let now = Arc::new(crate::dbg::View { status: crate::dbg::Status::Running, ..Default::default() });
        let v = available(None, &["Mine".into()], &Look { now: Some(&now), ..Look::empty() }, false);
        let has = |name: &str| v.iter().any(|d| d.name == name);
        assert!(has("Show registers") && has("Layout: Mine") && !has("Show disassembly") && !has("Save"));
    }

    /// Two rows with the same name would leave open which of them is meant.
    #[test]
    fn nothing_is_offered_twice() {
        let doc = Doc::new(1, crate::core::buffer::Buffer::from_vec(vec![0; 64]), 0.0);
        let now = Arc::new(crate::dbg::View { status: crate::dbg::Status::Running, ..Default::default() });
        for look in [Look::empty(), Look { now: Some(&now), ..Look::empty() }] {
            let v = available(Some(&doc), &["Mine".into()], &look, false);
            let mut names: Vec<_> = v.iter().map(|e| e.name.to_lowercase()).collect();
            names.sort();
            let twice: Vec<_> = names.windows(2).filter(|w| w[0] == w[1]).map(|w| &w[0]).collect();
            assert!(twice.is_empty(), "{twice:?}");
        }
    }
}
