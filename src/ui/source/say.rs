//! Questions in the program's words, `player->health > 5`. They are kept as a name in hexed's own
//! language, `"player->health > 5"`, so nothing that stores or sends a question has to know of them.
//! What the name means is looked up where it is asked: see `re::source::say`.
use super::{
    is_line,
    known::Pdb,
    names::{From, Words},
    values::{self, Here},
};
use crate::{
    core::ask::{Ask, How},
    dbg::{Place, moment::Moment},
    re::{
        source::say::{Known, Said, Say, Spot},
        types::{Type, Types, read},
    },
    ui::doc::Doc,
};
use std::{borrow::Cow, ops::Range, sync::Arc};

/// Said instead of a value that a compiler has moved around.
const UNSURE: &str = "Optimized code: the PDB does not say where this is here";

// ---------------------------------------------------------------- As they are kept

/// What is asked, and the end that gives it a name, ` as health`.
fn split(text: &str) -> (&str, &str) {
    match text.rfind(" as ").filter(|at| !text[*at..].contains('"')) {
        Some(at) => text.split_at(at),
        None => (text, ""),
    }
}

/// What stands in the quotes, if a question is nothing but a name in quotes.
fn unquoted(question: &str) -> Option<String> {
    let inner = question.trim().strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return None,
            '\\' => out.push(chars.next()?),
            c => out.push(c),
        }
    }
    let line = is_line(&out);
    Some(out).filter(|t| !t.is_empty() && !line)
}

fn quoted(typed: &str) -> String {
    format!("\"{}\"", typed.trim().replace('\\', "\\\\").replace('"', "\\\""))
}

/// A stored question as it is shown, and whether it is in the program's words.
pub fn shown(stored: &str) -> (Cow<'_, str>, bool) {
    let (question, name) = split(stored);
    match unquoted(question) {
        Some(q) => ((q + name).into(), true),
        None => (stored.into(), false),
    }
}

/// The other way round.
pub fn stored(typed: &str, own: bool) -> String {
    let (question, name) = split(typed);
    if own && !question.trim().is_empty() { quoted(question) + name } else { typed.into() }
}

/// The questions in a text for the log, without their brackets.
fn questions(log: &str) -> Vec<Range<usize>> {
    let (mut out, b, mut at) = (vec![], log.as_bytes(), 0);
    while at < b.len() {
        if b[at] == b'{' && b.get(at + 1) != Some(&b'{') {
            let (from, mut quote) = (at + 1, false);
            at = from;
            while at < b.len() && (quote || b[at] != b'}') {
                match b[at] {
                    b'\\' if quote => at += 1,
                    b'"' => quote = !quote,
                    _ => {}
                }
                at += 1;
            }
            out.push(from..at.min(b.len()));
        } else if b[at] == b'{' {
            at += 1;
        }
        at += 1;
    }
    out
}

fn each(log: &str, f: impl Fn(&str) -> String) -> String {
    let (mut out, mut at) = (String::new(), 0);
    for r in questions(log) {
        out += &log[at..r.start];
        out += &f(&log[r.clone()]);
        at = r.end;
    }
    out + &log[at..]
}

/// The same for a text of the log, in which each question has its own quotes.
pub fn log_shown(stored: &str) -> (Cow<'_, str>, bool) {
    let all = questions(stored);
    if all.is_empty() || all.iter().any(|r| unquoted(&stored[r.clone()]).is_none()) {
        return (stored.into(), false);
    }
    (each(stored, |q| unquoted(q).unwrap_or_default()).into(), true)
}

pub fn log_stored(typed: &str, own: bool) -> String {
    if own { each(typed, |q| if q.trim().is_empty() { q.into() } else { quoted(q) }) } else { typed.into() }
}

// ---------------------------------------------------------------- What they mean

/// The PDB of a place, the instruction in it, and the start of its module in hexed's language.
pub(super) fn there(doc: &Doc, at: &Place) -> Option<(Arc<Pdb>, u32, String)> {
    match at {
        Place::Module(m, rva) => {
            let open = doc.lines.modules.iter().find(|x| x.name.eq_ignore_ascii_case(m)).and_then(|x| x.open()).map(|l| l.pdb.clone());
            // A library is asked about before it loads. A program that was built again is not the one that is shown.
            let pdb = open.clone().filter(|_| !doc.buffer.changed_on_disk()).or_else(|| doc.lines.near.pdb(m)).or(open)?;
            Some((pdb, u32::try_from(*rva).ok()?, format!("\"{m}\"")))
        }
        Place::Address(va) => doc.lines.at(*va).map(|(i, l, rva)| (l.pdb.clone(), rva, format!("{:X}", doc.lines.modules[i].base))),
        _ => None,
    }
}

/// Whose words the code at a place is written in, such as `C++`. `None` without a text.
pub fn language(doc: &Doc, at: &Place) -> Option<&'static str> {
    let (pdb, rva, _) = there(doc, at)?;
    let lines = &pdb.lines;
    let file = lines.files().get(lines.at(rva)?.levels[0].file as usize)?;
    Some(match file.rsplit_once('.').map(|x| x.1) {
        Some("rs") => "Rust",
        Some("c") => "C",
        _ => "C++",
    })
}

fn with<R>(doc: &Doc, at: &Place, text: &str, ask: impl FnOnce(&Say, &Types, &dyn Fn(&str) -> Known<(Type, Spot)>) -> Result<R, String>) -> Result<R, String> {
    let Some((pdb, rva, base)) = there(doc, at) else { return Err("No source is known for this place".into()) };
    let lines = &pdb.lines;
    let found = lines.at(rva);
    let (level, function) = found.as_ref().map_or((0, ""), |at| (at.fresh(), &*at.levels[at.fresh()].function));
    let types = Types { libs: pdb.types.iter().chain(&doc.know.types.libs).cloned().collect() };
    let vars = lines.variables(rva);
    let words = Words { doc, types: &types, lines, vars: &vars, rva, level, function };
    let names = |n: &str| {
        let Some((v, from)) = words.find(n)? else { return Ok(None) };
        let base = match from {
            From::Here => base.clone(),
            From::At(va) => doc.lines.module(va).map_or_else(|| format!("{va:X}"), |(_, m)| format!("\"{}\"+{:X}", m.name, va - m.base)),
        };
        if v.lost || v.parts.iter().any(|p| p.maybe) {
            return Err(UNSURE.into());
        }
        if v.parts.is_empty() {
            return Err(format!("The compiler does not keep '{n}' here"));
        }
        let spot = v.spot(&base).map_err(String::from)?;
        Ok(Some(match (&v.ty, spot) {
            // A reference means what it leads to.
            (Type::Pointer(to), Spot::At(at)) if v.refers => ((**to).clone(), Spot::At(format!("[{at}]"))),
            (Type::Pointer(to), Spot::Value(at)) if v.refers => ((**to).clone(), Spot::At(at)),
            (ty, spot) => (ty.clone(), spot),
        }))
    };
    ask(&words.read(text)?, &types, &names)
}

fn asked(doc: &Doc, at: &Place, text: &str) -> Result<String, String> {
    with(doc, at, text, |say, types, names| say.asked(values::unread(types), names))
}

/// What the engine is asked instead. `None` if it is not in the program's words.
pub fn lowered(doc: &Doc, at: &Place, name: &str) -> Option<String> {
    asked(doc, at, name).ok()
}

/// What it is asked for a line of the log, and what the answer means.
pub fn told(doc: &Doc, at: &Place, name: &str) -> Option<(Ask, How)> {
    let (text, how) = with(doc, at, name, |say, types, names| say.told(values::unread(types), names)).ok()?;
    Some((Ask::parse(&text, doc.know.types.ptr() as u32 * 8).ok()?, how))
}

/// What is wrong with something typed in the program's words, for the code at a place.
pub fn wrong(doc: &Doc, at: &Place, typed: &str, log: bool) -> Option<String> {
    if !log {
        return asked(doc, at, split(typed).0).err();
    }
    questions(typed).into_iter().find_map(|r| if typed.len() == r.end { Some("A closing } is missing".into()) } else { with(doc, at, &typed[r], |say, types, names| say.told(values::unread(types), names)).err() })
}

/// What a question comes to in the call that is shown.
pub struct Answer {
    /// On one line, if it has such a form.
    pub text: Option<String>,
    /// Its type, if it is something of the program.
    pub ty: String,
    /// Its address and size, and where it leads.
    pub at: Option<(u64, u64)>,
    pub leads: Option<u64>,
    pub holds: Result<bool, String>,
    /// It is a yes or no by itself, as a comparison is, and not something of the program.
    pub decides: bool,
    /// The number that it is, if it is one and not a yes or no.
    pub number: Option<String>,
}

/// `None` while the call has no text.
pub fn answer(doc: &Doc, m: &Moment, typed: &str) -> Option<Result<Answer, String>> {
    let here = Here::new(doc, m)?;
    Some(here.said(split(typed).0).map(|said| here.with(|h| {
        let thing = if let Said::Thing(t) = &said { Some(t) } else { None };
        Answer {
            text: thing.map_or_else(|| said.line(h), |t| values::short(h, doc, t)),
            ty: thing.map_or(String::new(), |t| read::name(&t.ty)),
            at: thing.and_then(|t| Some((t.at?, h.types.size_of(&t.ty).max(1)))),
            leads: thing.and_then(|t| h.pointer(t)).filter(|va| *va != 0),
            holds: said.truth(h),
            decides: matches!(said, Said::Yes(_)),
            number: said.number(h),
        }
    })))
}

/// Whether the call that is shown is in the function of a place, where the same names mean the same.
pub fn within(doc: &Doc, m: &Moment, at: &Place) -> bool {
    let (Some(here), Some((pdb, rva, _))) = (Here::new(doc, m), there(doc, at)) else { return false };
    std::ptr::eq(here.lines, &*pdb.lines) && here.scene.code.contains(&rva)
}

/// A few questions to begin with, from the line that is shown.
pub fn tries(doc: &Doc, m: Option<&Moment>) -> Vec<(String, &'static str)> {
    let Some(here) = m.and_then(|m| Here::new(doc, m)) else { return vec![] };
    let named = here.scene.used.get(here.level).into_iter().flatten().filter(|n| here.said(n).is_ok());
    named.take(3).map(|n| (n.clone(), "in the line where the program stands")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_typed_in_the_programs_words_comes_back_as_it_was() {
        for typed in ["player->health > 5", "mode == \"none\"", "i", "path == \"C:\\\\x\"", "hero.health as health", "a + b as sum"] {
            let kept = stored(typed, true);
            assert_eq!(shown(&kept), (typed.into(), true), "{kept}");
            assert!(crate::core::ask::Ask::parse(split(&kept).0, 64).is_ok(), "{kept}");
        }
        assert_eq!(stored("mode == \"none\"", true), "\"mode == \\\"none\\\"\"");
        // What hexed's own words mean stays as it is, and so does a line.
        for text in ["rcx == 5", "\"game.exe\"+10", "\"main.cpp:20\"", "[rax] as health", "", "\"a\" + \"b\""] {
            assert_eq!(shown(text), (text.into(), false));
            assert_eq!(stored(text, false), text);
        }
        assert_eq!(stored("", true), "");
    }

    #[test]
    fn each_question_of_a_log_has_its_own_quotes() {
        let typed = "pass {i}: {hero.name} {{x}} {names[\"}\"]}";
        let kept = log_stored(typed, true);
        assert_eq!(kept, "pass {\"i\"}: {\"hero.name\"} {{x}} {\"names[\\\"}\\\"]\"}");
        assert_eq!(log_shown(&kept), (typed.into(), true));
        assert_eq!(log_shown("key = {text(rcx)}"), ("key = {text(rcx)}".into(), false));
        assert_eq!(log_shown("no question"), ("no question".into(), false));
    }
}
