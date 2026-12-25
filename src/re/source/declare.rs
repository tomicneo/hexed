//! Finds the declarations in a text of C, and the names of the fields in one.
//!
//! What a declaration means is for `types::parse` to say. This only knows where things stand, which
//! the parser forgets, and it is quick enough for all headers of an SDK.
use super::text::{Ink, is_word, parts};
use std::ops::Range;

/// A declaration at the top of a file, inside `extern "C" { }` or in a namespace.
#[derive(Clone, PartialEq, Debug)]
pub struct Declaration {
    /// From its first word to its semicolon.
    pub range: Range<usize>,
    /// The braces and what is between them, for a `struct`, `union`, `class` or `enum`.
    pub body: Option<Range<usize>>,
    /// Behind `struct`, and behind the braces or the type.
    pub names: Vec<Range<usize>>,
    /// In force at its end.
    pub pack: u8,
    /// Only for the compiler of interfaces, which reads some headers too, or written by it.
    pub idl: bool,
}

pub const KINDS: [&str; 5] = ["struct", "union", "class", "enum", "__interface"];

/// Words with parentheses that can stand in front of a brace without being a function.
fn attribute(word: &str) -> bool {
    matches!(word, "__declspec" | "alignas" | "__attribute__") || word.contains("ALIGN") || word.len() > 2 && word.starts_with('_') && word.ends_with('_') && !word.starts_with("__")
}

/// Everything declared in `text`, and what it defines by `#define` as numbers and names.
pub fn declarations(text: &str) -> (Vec<Declaration>, Vec<(&str, &str)>) {
    #[derive(Clone, Default)]
    struct State {
        /// Tokens of the declaration so far, without what is in braces.
        head: Vec<(Ink, Range<usize>)>,
        scopes: u32,
        depth: u32,
        parentheses: u32,
        /// Where its body is, and before which token of `head`.
        body: Option<(Range<usize>, usize)>,
        function: bool,
    }
    let mut out = vec![];
    let mut defines = vec![];
    let state = std::cell::RefCell::new(State::default());
    // For each open `#if`: what to go on from in its other branch, and whether it asks for the compiler
    // of interfaces, with the answer in this branch.
    let mut branches: Vec<(State, Option<bool>)> = vec![];
    let idl = std::cell::Cell::new(false);
    // How many branches are for it.
    let mut asking = 0u32;
    let packs = std::cell::RefCell::new((8u8, vec![]));
    let directive = |r: Range<usize>, _| {
        let line = text[r].trim_start_matches('#').trim_start();
        let word = &line[..line.bytes().take_while(|b| is_word(*b)).count()];
        let rest = line[word.len()..].trim();
        match word {
            // Both sides of a condition go on from the same place.
            "if" | "ifdef" | "ifndef" => {
                let asks = rest.contains("MIDL_PASS") || rest.contains("__midl");
                // Nobody nests them as deep as this.
                let state = if branches.len() < 64 { state.borrow().clone() } else { State::default() };
                branches.push((state, asks.then(|| word != "ifndef" && !rest.contains('!'))));
                asking += (branches.last().and_then(|b| b.1) == Some(true)) as u32;
            }
            "else" | "elif" => {
                if let Some((s, asks)) = branches.last_mut() {
                    asking -= (*asks == Some(true)) as u32;
                    *asks = asks.map(|yes| !yes && word == "else");
                    asking += (*asks == Some(true)) as u32;
                    let mut now = state.borrow_mut();
                    // The names of both sides count; only the braces must not be opened twice.
                    if now.depth != s.depth || now.head.is_empty() != s.head.is_empty() || now.scopes != s.scopes {
                        *now = s.clone();
                    }
                }
            }
            "endif" => {
                asking -= (branches.pop().and_then(|b| b.1) == Some(true)) as u32;
            }
            "define" => {
                let name = &rest[..rest.bytes().take_while(|b| is_word(*b)).count()];
                let value = rest[name.len()..].split("//").next().unwrap_or("").split("/*").next().unwrap_or("").trim();
                if !name.is_empty() && !rest[name.len()..].starts_with('(') && value.len() < 80 && !value.contains(['"', '\\', '\n', '{']) {
                    defines.push((name, value));
                }
            }
            "include" | "pragma" => {
                let args = match rest.trim_matches(['<', '>', '"']).rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase().as_str() {
                    "pshpack1.h" => "push,1",
                    "pshpack2.h" => "push,2",
                    "pshpack4.h" => "push,4",
                    "pshpack8.h" => "push,8",
                    "poppack.h" => "pop",
                    _ => match rest.strip_prefix("pack").filter(|_| word == "pragma").and_then(|r| r.trim_start().strip_prefix('(')) {
                        Some(r) => r.split(')').next().unwrap_or(""),
                        None => return,
                    },
                };
                let (now, stack) = &mut *packs.borrow_mut();
                if args.trim().is_empty() {
                    *now = 8;
                }
                for a in args.split(',').map(str::trim) {
                    match a {
                        "push" if stack.len() < 1000 => stack.push(*now),
                        "pop" => *now = stack.pop().unwrap_or(8),
                        a => *now = a.parse().ok().filter(|n| matches!(n, 1 | 2 | 4 | 8 | 16)).unwrap_or(*now),
                    }
                }
            }
            _ => {}
        }
        idl.set(asking > 0);
    };
    parts(text, directive, |ink, r| {
        let mut state = state.borrow_mut();
        let s = &mut *state;
        let word = &text[r.clone()];
        if s.depth > 0 {
            match word {
                "{" if ink == Ink::Sign => s.depth += 1,
                "}" if ink == Ink::Sign => {
                    s.depth -= 1;
                    if s.depth == 0 {
                        match &mut s.body {
                            Some(b) => b.0.end = r.end,
                            None if s.function => *s = State { scopes: s.scopes, ..Default::default() },
                            None => {}
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        let token = |i: usize| s.head.get(i).map_or("", |t| &text[t.1.clone()]);
        match word {
            _ if ink != Ink::Sign => {}
            "(" => s.parentheses += 1,
            ")" => s.parentheses = s.parentheses.saturating_sub(1),
            "{" if s.parentheses == 0 => {
                let n = s.head.len();
                if n > 1 && token(n - 2) == "extern" && s.head[n - 1].0 == Ink::Quote || (0..n).any(|i| token(i) == "namespace") {
                    *s = State { scopes: s.scopes + 1, ..Default::default() };
                    return;
                }
                let kind = (0..n).any(|i| KINDS.contains(&token(i)));
                let called = n > 0 && token(n - 1) == ")" && {
                    let open = (0..n).rev().scan(0, |d, i| { *d += (token(i) == ")") as i32 - (token(i) == "(") as i32; Some((*d, i)) }).find(|d| d.0 == 0).map_or(0, |d| d.1);
                    open == 0 || !attribute(token(open - 1))
                };
                s.depth = 1;
                if kind && !called && token(n.wrapping_sub(1)) != "=" && s.body.is_none() {
                    s.body = Some((r.clone(), n));
                } else if token(n.wrapping_sub(1)) != "=" {
                    s.function = true;
                }
                return;
            }
            "}" => {
                *s = State { scopes: s.scopes.saturating_sub(1), ..Default::default() };
                return;
            }
            ";" if s.parentheses == 0 => {
                // In front may stand macros that have nothing to do with it.
                // Behind a body, `typedef` begins something that is missing its semicolon.
                let front = s.body.as_ref().map_or(s.head.len(), |b| b.1);
                let first = (0..front).find(|&i| token(i) == "typedef").or_else(|| (0..s.head.len()).find(|&i| KINDS.contains(&token(i))));
                if let Some(first) = first {
                    let range = s.head[first].1.start..r.end;
                    let names = names(text, &s.head[first..], s.body.as_ref().map(|b| b.1.saturating_sub(first)));
                    if !names.is_empty() {
                        out.push(Declaration { range, body: s.body.take().map(|b| b.0), names, pack: packs.borrow().0, idl: idl.get() });
                    }
                }
                *s = State { scopes: s.scopes, ..Default::default() };
                return;
            }
            _ => {}
        }
        // Anything this long without an end is no declaration.
        if s.head.len() < 4000 {
            s.head.push((ink, r));
        }
    });
    (out, defines)
}

/// The names that a declaration of a type introduces. `body` is the token that its body stands before.
fn names(text: &str, head: &[(Ink, Range<usize>)], body: Option<usize>) -> Vec<Range<usize>> {
    let word = |i: usize| head.get(i).map_or("", |t| &text[t.1.clone()]);
    let mut out = vec![];
    if let Some(body) = body {
        // `struct __declspec(align(16)) EXPORT Tag final : Base {`
        let start = (0..body).find(|&i| KINDS.contains(&word(i))).unwrap_or(0);
        let end = (start..body).find(|&i| matches!(word(i), ":" | "final")).unwrap_or(body);
        if end > start + 1 && head[end - 1].0 == Ink::Name && !KINDS.contains(&word(end - 1)) {
            out.push(head[end - 1].1.clone());
        }
    }
    if word(0) != "typedef" {
        return out;
    }
    let (mut depth, first) = (0, body.unwrap_or(1));
    for i in first..head.len() {
        match word(i) {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ => {}
        }
        // A name of its own, or `(*NAME)(`.
        let own = depth == 0 && matches!(word(i + 1), "" | "," | "[");
        let function = depth == 1 && matches!(word(i + 1), ")" | "[") && (word(i - 1) == "*" || head[i - 1].0 == Ink::Name && word(i.wrapping_sub(2)) == "(") && matches!(word(i + 2), "(" | "]");
        if head[i].0 == Ink::Name && (own || function) {
            out.push(head[i].1.clone());
        }
    }
    out
}

/// The names in the body of an `enum`.
pub fn constants(text: &str, body: Range<usize>) -> Vec<&str> {
    constant_places(text, body).into_iter().map(|r| &text[r]).collect()
}

/// Where the names in the body of an `enum` stand.
pub fn constant_places(text: &str, body: Range<usize>) -> Vec<Range<usize>> {
    let mut out = vec![];
    let mut fresh = true;
    let start = body.start;
    words(&text[body], |w, r| {
        if fresh && is_word(w.as_bytes()[0]) {
            out.push(r.start + start..r.end + start);
        }
        fresh = matches!(w, "{" | ",");
    });
    out
}

/// A name in the body of a structure.
#[derive(Clone, PartialEq, Debug)]
pub struct Member {
    pub at: Range<usize>,
    /// With the members it is in: `u.Function`. Those without a name are left out.
    pub path: String,
    /// It belongs to a type that is only defined here and is no member itself.
    pub nested: bool,
    /// The statement it is in, with its semicolon and with the braces of a type that is spelled out
    /// in it. Empty where a statement has no end.
    pub decl: Range<usize>,
}

/// What ends with a semicolon in the body of a structure.
#[derive(Clone, PartialEq, Debug)]
pub struct Statement {
    pub range: Range<usize>,
    /// The members of a structure that is spelled out in it, with their braces.
    pub body: Option<Range<usize>>,
    /// The name of the structure or `enum` spelled out in it, and which of `KINDS` that is.
    pub tag: Option<Range<usize>>,
    pub kind: Option<&'static str>,
    /// A `typedef`, a `static` or a function, which has no place in an instance.
    pub other: bool,
}

/// A body taken apart.
pub struct Outline {
    /// In the order of the text.
    pub members: Vec<Member>,
    /// Those inside of another one come before it.
    pub statements: Vec<Statement>,
    /// Lines such as `#if` are among them, so that not all of it needs to apply.
    pub directives: bool,
}

/// The declaration that `members` is reading.
#[derive(Clone, Copy, Default)]
struct Reading {
    /// Whether something was read yet.
    begun: bool,
    /// A `typedef`, a `static` and the like, which are no fields.
    other: bool,
    /// The first of `KINDS` in it.
    kind: Option<&'static str>,
    /// Open `<`, and whether parentheses were closed outside of them, as those of a function are.
    angles: u32,
    function: bool,
    /// The parentheses that are open belong to something like `alignas`.
    attribute: bool,
    /// Behind the `:` that is followed by what a constructor sets.
    sets: bool,
}

/// A brace that is open.
struct Open {
    /// How many members came before it.
    from: usize,
    /// Whether it holds members.
    holds: bool,
    /// Whether it is a type with a name of its own.
    tagged: bool,
    /// The declaration goes on behind it, as it does not behind the body of a function.
    rest: Option<Reading>,
    /// Where the brace is, the name in front of it, and what it is the body of.
    at: usize,
    tag: Option<Range<usize>>,
    kind: Option<&'static str>,
    /// Where the statement around it begins, and how many members came before that.
    begun: Option<(usize, usize)>,
}

/// The fields in a body, as they stand there, whatever the conditions around them say.
pub fn members(text: &str, body: Range<usize>) -> Vec<Member> {
    outline(text, body).members
}

/// The fields in a body, and the statements that they stand in.
pub fn outline(text: &str, body: Range<usize>) -> Outline {
    /// Deeper ones belong to no structure that somebody wrote.
    const DEEPEST: usize = 32;
    const MOST: usize = 1 << 16;
    let mut parts_of: Vec<(Ink, Range<usize>)> = vec![];
    let start = body.start;
    let mut directives = false;
    parts(&text[body], |_, _| directives = true, |ink, r| parts_of.push((ink, r.start + start..r.end + start)));
    let word = |i: usize| parts_of.get(i).map_or("", |t| &text[t.1.clone()]);
    let mut out: Vec<Member> = vec![];
    let mut open: Vec<Open> = vec![];
    // Members inside braces that were just closed, waiting for the name behind them, and whether the
    // type there has a name.
    let mut inner: Option<(usize, bool)> = None;
    let (mut brackets, mut parentheses) = (0, 0);
    let mut now = Reading::default();
    let mut statements: Vec<Statement> = vec![];
    // The statement that is being read, as in `Open::begun`, and the last type spelled out in it.
    let mut begun: Option<(usize, usize)> = None;
    let mut spelled: Option<(Option<Range<usize>>, Option<Range<usize>>, Option<&'static str>)> = None;
    for i in 0..parts_of.len() {
        let ink = parts_of[i].0;
        if ink != Ink::Sign || !matches!(word(i), "{" | "}" | ";") {
            begun.get_or_insert((parts_of[i].1.start, out.len()));
        }
        let before = |n: usize| i.checked_sub(n).map_or("", word);
        let named = |n: usize| i >= n && parts_of[i - n].0 == Ink::Name;
        match word(i) {
            w if ink != Ink::Sign => {
                now.other |= matches!(w, "static" | "friend") || !now.begun && matches!(w, "typedef" | "using");
                now.kind = now.kind.or_else(|| KINDS.into_iter().find(|k| *k == w && now.angles == 0));
            }
            "{" => {
                let body = now.function && !named(1) && before(1) != "=";
                let holds = open.last().is_none_or(|o| o.holds && now.kind.is_some_and(|k| k != "enum") && !body && before(1) != "=") && open.len() < DEEPEST;
                // Behind it stand the names of the type, or it is a value: `int a{1};`, `int a[] = {1};`, `X() : a{1} {`
                let rest = !body && (now.kind.is_some() || matches!(before(1), "=" | "]") || named(1) && (!now.function || now.sets));
                let tag = named(1).then(|| parts_of[i - 1].1.clone());
                open.push(Open { from: out.len(), holds, tagged: named(1), rest: rest.then(|| Reading { kind: None, ..now }), at: parts_of[i].1.start, tag, kind: now.kind, begun: begun.take() });
                (now, inner, spelled) = (Reading::default(), None, None);
                continue;
            }
            "}" => {
                let Some(o) = open.pop() else { continue };
                inner = Some((o.from, o.tagged)).filter(|_| o.holds);
                begun = o.begun.filter(|_| o.rest.is_some());
                spelled = Some((o.holds.then_some(o.at..parts_of[i].1.end), o.tag, o.kind)).filter(|_| o.kind.is_some() && begun.is_some());
                now = o.rest.unwrap_or_default();
                continue;
            }
            ";" if parentheses == 0 => {
                if let Some((from, _)) = inner.filter(|i| i.1 && before(1) == "}" || now.other) {
                    out[from..].iter_mut().for_each(|m| m.nested = true);
                }
                if let Some((start, from)) = begun.take() {
                    let range = start..parts_of[i].1.end;
                    let mut named = false;
                    for m in out[from..].iter_mut().filter(|m| m.decl == (start..start)) {
                        (m.decl, named) = (range.clone(), true);
                    }
                    let (body, tag, kind) = spelled.take().unwrap_or_default();
                    statements.push(Statement { range, body, tag, kind, other: now.other || now.function && !named });
                }
                (now, inner, spelled) = (Reading::default(), None, None);
                continue;
            }
            ":" if matches!(before(1), "public" | "private" | "protected") => {
                (now, begun) = (Reading::default(), None);
                continue;
            }
            ":" => now.sets |= now.function,
            "<" => now.angles += 1,
            ">" => now.angles = now.angles.saturating_sub(1),
            "(" => {
                now.attribute |= parentheses == 0 && attribute(before(1));
                parentheses += 1;
            }
            ")" => {
                parentheses -= 1;
                now.function |= parentheses == 0 && now.angles == 0 && !now.attribute;
                now.attribute &= parentheses != 0;
            }
            "[" => brackets += 1,
            "]" => brackets -= 1,
            _ => {}
        }
        now.begun = true;
        if ink != Ink::Name || !open.last().is_some_and(|o| o.holds) || brackets != 0 || i == 0 || now.other || now.sets || out.len() >= MOST {
            continue;
        }
        let typed = matches!(parts_of[i - 1].0, Ink::Name | Ink::Keyword) && !KINDS.contains(&before(1)) || matches!(before(1), "*" | "&" | "}" | ")" | ">" | ",");
        let value = word(i + 1) == "{" && now.kind.is_none() && !now.function;
        let plain = parentheses == 0 && typed && (value || matches!(word(i + 1), ";" | "," | "[" | ":" | "="));
        let pointer = parentheses == 1 && matches!(word(i + 1), ")" | "[") && before(1) == "*" && (1..=4).any(|n| before(n) == "(") && (i + 1..i + 6).any(|j| word(j) == ")" && matches!(word(j + 1), "(" | "["));
        if !(plain || pointer) || word(i).starts_with("DUMMY") || word(i).starts_with("_ANONYMOUS_") {
            continue;
        }
        // Several names behind one body: only the first gets its members.
        if let Some((from, _)) = inner.take() {
            out[from..].iter_mut().filter(|m| !m.nested).for_each(|m| m.path = format!("{}.{}", word(i), m.path));
        }
        out.push(Member { at: parts_of[i].1.clone(), path: word(i).to_string(), nested: false, decl: begun.map_or(0..0, |b| b.0..b.0) });
    }
    Outline { members: out, statements, directives }
}

/// The words and signs of a text, without comments and directives.
pub fn words<'a>(text: &'a str, mut f: impl FnMut(&'a str, Range<usize>)) {
    parts(text, |_, _| {}, |_, r| f(&text[r.clone()], r));
}
