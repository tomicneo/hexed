//! What is called like the text that is typed, besides commands: symbols, types, source files and strings.
//!
//! There can be hundreds of thousands of each, so they are gone through away from the frame. The best few of
//! every kind come back, and how many more there are.
use super::{Mode, Scratch, item, item_count, item_name, lit, place, rate, score, shadowed, type_at, type_count};
use crate::{
    core::jobs::{Job, Token},
    re::{image::{Image, qualified}, know::Knowledge, strings::Hit},
    ui::{
        doc::{Action, Doc},
        panels::common::contains,
        source,
        widgets::{commas, ph, plural},
    },
};
use eframe::egui::Context;
use rayon::prelude::*;
use std::sync::Arc;

/// Fewer letters are in nearly everything.
pub const LEAST: usize = 2;
/// From so many letters on it is no accident that a string begins with them.
const TELLING: usize = 4;
/// How much a name that is equal to the text, or begins with it, is better than any other.
const FIRST: i32 = 10_000;

/// A line of the list that is not a command.
#[derive(Clone, Default, Debug)]
pub struct Name {
    pub name: String,
    pub icon: &'static str,
    /// What it is, in words.
    pub kind: String,
    /// Where it is.
    pub place: String,
    pub leads: Leads,
    /// Characters of the name that matched.
    pub marks: Vec<usize>,
    /// The name is one from the file and not in hexed's words.
    pub mono: bool,
}

/// What Enter does with it.
#[derive(Clone, Default, Debug)]
pub enum Leads {
    #[default]
    Nowhere,
    To(Action),
    /// Goes on in this mode with this text.
    On(Mode, String),
}

/// The best of one kind, and how many there are.
#[derive(Default)]
pub struct Part {
    best: Vec<(i32, usize)>,
    total: usize,
    /// The best is equal to the text or begins with it.
    pub first: bool,
}

/// All that is gone through, for a job.
pub struct Hay {
    /// What the file is called.
    own: String,
    image: Option<Arc<Image>>,
    know: Arc<Knowledge>,
    files: Arc<Vec<String>>,
    strings: Option<Arc<Vec<Hit>>>,
}

#[derive(Default)]
pub struct Found {
    pub symbols: Part,
    pub types: Part,
    pub files: Part,
    /// None where they are not read yet.
    pub strings: Option<Part>,
}

impl Hay {
    pub fn new(doc: &Doc) -> Self {
        Self { own: doc.name.clone(), image: doc.image.clone(), know: doc.know.clone(), files: source::files(doc).clone(), strings: doc.strings.read() }
    }

    fn search(&self, q: &str, token: &Token) -> Found {
        let types = &self.know.types;
        let whole = q.trim();
        let last = qualified(whole).map_or(whole, |n| n.1);
        let first = |n: &str, s: i32| if begins(n, whole) || begins(n, last) { s + FIRST } else { s };
        let name = |n: &str, room: &mut Scratch| score(q, n, room).map(|s| first(n, s));
        Found {
            symbols: self.image.as_deref().map_or_else(Part::default, |i| Part::of(i.sections.len() + i.symbols.len(), 5, token, |n, room| rate(q, i, &self.own, n, room).map(|s| first(item_name(i, n), s)))),
            types: Part::of(type_count(types), 3, token, |n, room| {
                let (l, d) = type_at(types, n)?;
                let of = &types.libs[l].defs[d].name;
                name(of, room).filter(|_| !shadowed(types, l, of))
            }),
            files: Part::of(self.files.len(), 3, token, |n, room| name(source::name_of(&self.files[n]), room)),
            strings: self.strings.as_ref().map(|all| strings(all, whole, token)),
        }
    }
}

/// Go through all names for a text in small letters.
pub fn look(ctx: &Context, doc: &Doc, q: String) -> Job<Found> {
    let hay = Hay::new(doc);
    Job::spawn(Doc::wake(ctx), move |t| hay.search(&q, t))
}

/// Go through the strings alone, once they are read.
pub fn look_in(ctx: &Context, all: Arc<Vec<Hit>>, q: String) -> Job<Part> {
    Job::spawn(Doc::wake(ctx), move |t| strings(&all, q.trim(), t))
}

fn strings(all: &[Hit], q: &str, token: &Token) -> Part {
    let mut part = Part::of(all.len(), 5, token, |n, _| {
        let text = all[n].text.trim_start();
        if !contains(text, q) {
            return None;
        }
        // Of those that are equally good the shortest says the least besides what was looked for.
        let rest = (text.len() - q.len()).min(999) as i32;
        Some(if at_start(text, q) { FIRST - rest } else { -rest })
    });
    part.first &= q.chars().count() >= TELLING;
    part
}

impl Part {
    /// `rate` says how good each of so many is, if it matches at all.
    fn of(count: usize, most: usize, token: &Token, rate: impl Fn(usize, &mut Scratch) -> Option<i32> + Sync) -> Self {
        let one = |room: &mut Scratch, n: usize| if token.cancelled() { None } else { rate(n, room).map(|s| (s, n)) };
        let mut all: Vec<(i32, usize)> = (0..count).into_par_iter().map_init(Scratch::default, one).flatten_iter().collect();
        let total = all.len();
        let key = |&(s, n): &(i32, usize)| (-s, n);
        if total > most {
            all.select_nth_unstable_by_key(most, key);
            all.truncate(most);
        }
        all.sort_by_key(key);
        Self { first: all.first().is_some_and(|b| b.0 > FIRST / 2), best: all, total }
    }

    /// The same for a list that has begun already, in which it comes last.
    pub fn below(self) -> Self {
        Self { first: false, ..self }
    }

    fn rows(&self, each: impl Fn(usize) -> Option<Name>, all: impl FnOnce() -> (&'static str, &'static str, Leads)) -> Vec<Name> {
        let mut rows: Vec<Name> = self.best.iter().filter_map(|b| each(b.1)).collect();
        if self.total > self.best.len() {
            let (name, icon, leads) = all();
            rows.push(Name { name: name.into(), icon, kind: commas(self.total as u64), leads, ..Default::default() });
        }
        rows
    }
}

/// The name of a symbol or section as a line, with its address, as Symbols and Structure show it.
pub fn symbol(image: &Image, n: usize, marks: Vec<usize>) -> Option<Name> {
    let it = item(image, n)?;
    let leads = Leads::To(match it.offset {
        Some(at) => Action::Goto(at),
        None => Action::Toast(format!("{} has no bytes in this file", it.name)),
    });
    let kind = if it.detail.is_empty() { it.kind } else { it.detail };
    let place = if it.va != 0 { format!("{:X}", it.va) } else { place(it.offset) };
    Some(Name { name: it.name.into(), icon: it.icon, kind: kind.into(), place, leads, marks, mono: true })
}

/// What was found as titled parts, and whether the best of each is equal to the text or begins with it.
/// `text` is as it was typed. The document is still the one that was gone through.
pub fn parts(found: &Found, doc: &Doc, text: &str) -> Vec<(&'static str, bool, Vec<Name>)> {
    let q = text.to_lowercase();
    let types = &doc.know.types;
    let marks = |name: &str| lit(&q, name);
    let on = |mode| Leads::On(mode, text.trim().into());
    let symbols = found.symbols.rows(|n| doc.image.as_deref().filter(|_| n < item_count(doc)).and_then(|i| symbol(i, n, marks(item_name(i, n)))), || ("All in Symbols", ph::AT, on(Mode::Symbols)));
    let kinds = found.types.rows(
        |n| {
            let (l, d) = type_at(types, n)?;
            let (lib, d) = (&types.libs[l], &types.libs[l].defs[d]);
            Some(Name { name: d.name.to_string(), icon: ph::SHAPES, kind: lib.name.clone(), place: plural(d.size as u64, "byte", "bytes"), leads: Leads::On(Mode::Types, d.name.to_string()), marks: marks(&d.name), mono: true })
        },
        || ("All in Types", ph::SHAPES, on(Mode::Types)),
    );
    let files = found.files.rows(
        |n| {
            let file = source::files(doc).get(n)?;
            let name = source::name_of(file);
            // Many a project has several files of one name.
            let folder = file[..file.len() - name.len()].trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default();
            Some(Name { name: name.into(), icon: ph::FILE_CODE, kind: folder.into(), leads: Leads::To(Action::Line { file: file.clone(), line: 1 }), marks: marks(name), ..Default::default() })
        },
        || ("All in Source files", ph::FILE_MAGNIFYING_GLASS, on(Mode::Files)),
    );
    let mut all = vec![("Symbols", found.symbols.first, symbols), ("Types", found.types.first, kinds), ("Source files", found.files.first, files)];
    if let Some(s) = &found.strings {
        all.push(("Strings", s.first, texts(s, doc, text)));
    }
    all.retain(|p| !p.2.is_empty());
    all
}

/// The strings among it.
pub fn texts(part: &Part, doc: &Doc, text: &str) -> Vec<Name> {
    let q = text.trim().to_lowercase();
    part.rows(
        |n| {
            let h = doc.strings.hits.get(n)?;
            // One line of it, as the panel shows it.
            let name: String = h.text.trim_start().chars().take(200).collect();
            let from = name.to_ascii_lowercase().find(&q).map(|b| name[..b].chars().count());
            let marks = from.map_or(vec![], |f| (f..f + q.chars().count()).collect());
            let leads = Leads::To(Action::Select(h.offset..h.offset + h.len));
            Some(Name { name, icon: ph::QUOTES, kind: if h.wide { "wide".into() } else { String::new() }, place: place(Some(h.offset)), leads, marks, mono: true })
        },
        || ("All in Strings", ph::QUOTES, Leads::To(Action::Strings(text.trim().into()))),
    )
}

fn at_start(text: &str, q: &str) -> bool {
    text.as_bytes().get(..q.len()).is_some_and(|t| t.eq_ignore_ascii_case(q.as_bytes()))
}

/// Whether a name begins with a text in small letters. What stands before it says only where it belongs, as in
/// `core::fmt::write` and `KERNEL32.CreateFileW`, or how it was written down, as in `_main`.
fn begins(name: &str, q: &str) -> bool {
    let own = |i: usize| i == 0 || matches!(name.as_bytes()[i - 1], b':' | b'!' | b'.');
    !q.is_empty() && (0..name.len()).filter(|i| own(*i)).any(|i| {
        let rest = &name.as_bytes()[i..];
        let bare = rest.iter().position(|b| *b != b'_').unwrap_or(0);
        [0, bare].iter().any(|n| rest[*n..].get(..q.len()).is_some_and(|t| t.eq_ignore_ascii_case(q.as_bytes())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_begins_behind_what_it_belongs_to() {
        for name in ["main", "Main_loop", "_main", "__main", "app::main", "app::_main", "KERNEL32.mainframe", ".main"] {
            assert!(begins(name, "main"), "{name}");
        }
        for name in ["domain", "re_main", "app::remain", "mai", ""] {
            assert!(!begins(name, "main"), "{name}");
        }
        assert!(!begins("main", ""));
    }

    #[test]
    fn strings_are_rated_by_where_the_text_is() {
        let hit = |t: &str| Hit { offset: 0, len: t.len() as u64, wide: false, text: t.into() };
        let all: Vec<Hit> = ["a wrong password", "  Wrong password again", "wrong password", "passport", "WRONG"].map(hit).into();
        let of = |q| {
            let p = strings(&all, q, &Token::default());
            (p.best.iter().map(|b| b.1).collect::<Vec<_>>(), p.first)
        };
        assert_eq!(of("wrong"), (vec![4, 2, 1, 0], true));
        assert_eq!(of("pass"), (vec![3, 2, 0, 1], true));
        assert_eq!(of("wr").1, false, "two letters begin many a string by accident");
        assert_eq!(of("nobody"), (vec![], false));
    }

    #[test]
    fn half_a_million_strings_are_gone_through_quickly() {
        let all: Vec<Hit> = (0..500_000).map(|n| Hit { offset: n, len: 40, wide: false, text: format!("some words that say nothing, number {n}") }).collect();
        let t = std::time::Instant::now();
        let p = strings(&all, "number 49999", &Token::default());
        assert_eq!((p.total, p.best.len()), (11, 5));
        println!("went through 500,000 strings in {:?}", t.elapsed());
        assert!(t.elapsed().as_millis() < 3000, "{:?}", t.elapsed());
    }
}
