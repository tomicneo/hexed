//! Texts, ready to be drawn a screen at a time.
use std::{
    ops::Range,
    path::{Path, PathBuf},
};

/// Where a text comes from.
#[derive(Clone, PartialEq, Debug)]
pub enum From {
    /// `changed`: not what the program was built from, so lines may be off.
    File { path: PathBuf, changed: bool },
    /// C declarations that the user wrote in this project.
    Yours,
    /// Written out by hexed from what it knows.
    Written,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    C,
    Rust,
    Plain,
}

impl Language {
    /// By the ending of a file name. Headers of the standard library have none.
    pub fn of(path: &str) -> Self {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        match name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).as_deref() {
            Some("rs") => Self::Rust,
            None | Some("c" | "h" | "cc" | "cpp" | "cxx" | "c++" | "hh" | "hpp" | "hxx" | "h++" | "inl" | "inc" | "ipp" | "tcc" | "ixx" | "cppm" | "idl" | "m" | "mm") => Self::C,
            _ => Self::Plain,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ink {
    Name,
    Keyword,
    Number,
    /// Texts and characters.
    Quote,
    Comment,
    /// `#include` and its like, attributes and macros of Rust.
    Directive,
    Sign,
}

/// What a line begins in the middle of.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Inside {
    #[default]
    Code,
    /// Comments of Rust lie inside each other.
    Comment(u16),
    Quote,
    /// Ends with a quote and this many `#`.
    Raw(u8),
    /// `R"x(`: where `x` stands in the whole text.
    Marked(u32, u8),
    Directive,
}

/// A piece of text by line and byte columns. Lines count from 1, as everywhere.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Span {
    pub line: u32,
    pub cols: Range<u32>,
}

/// A file of text, or a definition written out. Cheap to share and to draw a screen of.
pub struct Text {
    pub name: String,
    pub from: From,
    pub language: Language,
    all: String,
    /// Where each line starts, and in the middle of what.
    lines: Vec<(u32, Inside)>,
}

/// Larger files are not shown as text.
pub const LARGEST: u64 = 32 << 20;

/// Nor those with more lines, of which each costs more than the bytes it needs in the file.
const MOST: usize = 4_000_000;

/// As much of a line is shown. Files made by programs can be one line of megabytes.
const WIDEST: usize = 4096;

impl Text {
    pub fn new(name: impl Into<String>, from: From, text: String) -> Self {
        let name = name.into();
        let language = if matches!(from, From::File { .. }) { Language::of(&name) } else { Language::C };
        let mut lines = Vec::with_capacity(memchr::memchr_iter(b'\n', text.as_bytes()).count() + 1);
        let (mut at, mut inside) = (0, Inside::Code);
        for line in text.split_inclusive('\n') {
            lines.push((at as u32, inside));
            inside = scan(&text, at..at + line.len(), language, inside, |_, _| {});
            at += line.len();
        }
        Self { name, from, language, all: text, lines }
    }

    /// The text in the bytes of a file, as a sentence if there is none.
    pub fn decode(bytes: &[u8]) -> Result<String, String> {
        if bytes.len() as u64 > LARGEST {
            return Err("The file is larger than 32 MB, so it is not shown as text".into());
        }
        let wide = |of: fn([u8; 2]) -> u16| String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(|b| of([b[0], b[1]])).collect::<Vec<_>>());
        let text = match bytes {
            [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
            [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
            _ => {
                let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
                // What is not UTF-8 is from a time when a byte was a character.
                std::str::from_utf8(bytes).map_or_else(|_| bytes.iter().map(|&b| b as char).collect(), str::to_string)
            }
        };
        if text.contains('\0') {
            return Err("The file is not text".into());
        }
        if memchr::memchr_iter(b'\n', text.as_bytes()).count() > MOST {
            return Err("The file has more than 4 million lines, so it is not shown as text".into());
        }
        Ok(text)
    }

    /// The file that it was read from.
    pub fn path(&self) -> Option<&Path> {
        if let From::File { path, .. } = &self.from { Some(path) } else { None }
    }

    /// Where the lines begin in the bytes that it was decoded from.
    pub fn starts(bytes: &[u8]) -> Vec<u64> {
        let wide = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
        let ends = memchr::memchr_iter(b'\n', bytes).filter(|at| !wide || bytes[at ^ 1] == 0).map(|at| if wide { (at | 1) + 1 } else { at + 1 });
        std::iter::once(0).chain(ends).map(|at| at as u64).collect()
    }

    pub fn all(&self) -> &str {
        &self.all
    }

    /// Number of lines.
    pub fn count(&self) -> u32 {
        self.lines.len() as u32
    }

    fn range(&self, line: u32) -> Range<usize> {
        let i = line.wrapping_sub(1) as usize;
        let Some(start) = self.lines.get(i) else { return 0..0 };
        let end = self.lines.get(i + 1).map_or(self.all.len(), |l| l.0 as usize);
        start.0 as usize..end
    }

    pub(super) fn start(&self, line: u32) -> Option<usize> {
        self.lines.get(line.wrapping_sub(1) as usize).map(|l| l.0 as usize)
    }

    /// What is shown of a line: all but its end, and only the start of one that is very long.
    fn shown(&self, line: u32) -> Range<usize> {
        let range = self.range(line);
        let len = self.all[range.clone()].trim_end_matches(['\n', '\r']).len();
        range.start..range.start + self.all[range].floor_char_boundary(len.min(WIDEST))
    }

    /// A line without its end, empty where there is none. Of a very long one only the start, so a
    /// `Span` can lie behind what is given here.
    pub fn line(&self, line: u32) -> &str {
        &self.all[self.shown(line)]
    }

    /// Whether `line` leaves something out.
    pub fn is_cut(&self, line: u32) -> bool {
        !self.all[self.shown(line).end..self.range(line).end].trim_end_matches(['\n', '\r']).is_empty()
    }

    /// What the parts of a line are, in order. What lies between them is space.
    pub fn inks(&self, line: u32) -> Vec<(Range<usize>, Ink)> {
        let range = self.shown(line);
        let mut out = vec![];
        if let Some(l) = self.lines.get(line.wrapping_sub(1) as usize) {
            scan(&self.all, range.clone(), self.language, l.1, |ink, r| out.push((r.start - range.start..r.end - range.start, ink)));
        }
        out
    }

    /// The place of a byte of the whole text.
    pub(super) fn span(&self, bytes: Range<usize>) -> Span {
        let i = self.lines.partition_point(|l| l.0 as usize <= bytes.start).saturating_sub(1);
        let start = self.lines.get(i).map_or(0, |l| l.0);
        Span { line: i as u32 + 1, cols: bytes.start as u32 - start..bytes.end as u32 - start }
    }

    /// The name under a byte column, with what leads to it: on `health` in `player->health` that is
    /// `player->health`, on `player` only `player`. An index counts if it is a number or a name.
    pub fn name(&self, line: u32, col: u32) -> Option<(Span, String)> {
        let text = self.line(line);
        let parts: Vec<(Range<usize>, Ink)> = self.inks(line).into_iter().filter(|p| p.1 != Ink::Comment).collect();
        let at = parts.iter().position(|p| p.0.contains(&(col as usize)))?;
        let word = |i: usize| parts.get(i).map(|p| &text[p.0.clone()]);
        if parts[at].1 != Ink::Name && !(parts[at].1 == Ink::Keyword && matches!(word(at), Some("this" | "self"))) {
            return None;
        }
        let mut first = at;
        while let Some(before) = first.checked_sub(1).filter(|&i| matches!(word(i), Some("." | "->" | "::"))) {
            // `::name` stands by itself, and so does the end of a range, `0..name`.
            let Some(mut to) = before.checked_sub(1).filter(|&i| word(i) != Some(".") && (word(before) != Some("::") || parts[i].1 == Ink::Name || word(i) == Some(">"))) else { break };
            // Over indices, to what is indexed.
            while word(to) == Some("]") && to >= 3 && word(to - 2) == Some("[") && matches!(parts[to - 1].1, Ink::Name | Ink::Number) {
                to -= 3;
            }
            if parts[to].1 != Ink::Name && !matches!(word(to), Some("this" | "self")) {
                // The rest is not a name, so this is not one of a variable either.
                return None;
            }
            first = to;
        }
        let chain: String = parts[first..=at].iter().map(|p| &text[p.0.clone()]).collect();
        let r = &parts[at].0;
        Some((Span { line, cols: r.start as u32..r.end as u32 }, chain))
    }
}

/// Go through the parts of one line, and say what the next one begins in the middle of.
fn scan(all: &str, line: Range<usize>, language: Language, mut inside: Inside, mut part: impl FnMut(Ink, Range<usize>)) -> Inside {
    let b = &all.as_bytes()[..line.end];
    let mut end = line.end;
    while end > line.start && matches!(b[end - 1], b'\n' | b'\r') {
        end -= 1;
    }
    let mut at = line.start;
    if language == Language::Plain {
        return inside;
    }
    let rust = language == Language::Rust;
    let goes_on = !rust && end > at && b[end - 1] == b'\\';
    let mut first = inside == Inside::Code;
    // Whether the end of the line ends a directive.
    let mut directive = inside == Inside::Directive;
    loop {
        let from = at;
        match inside {
            Inside::Comment(mut depth) => {
                while at < end && depth > 0 {
                    // Quick over the long comments of headers.
                    let Some(next) = memchr::memchr2(b'*', b'/', &b[at..end]) else {
                        at = end;
                        break;
                    };
                    at += next;
                    match b.get(at..at + 2) {
                        Some(b"*/") => (depth, at) = (depth - 1, at + 2),
                        Some(b"/*") if rust => (depth, at) = (depth.saturating_add(1), at + 2),
                        _ => at += 1,
                    }
                }
                at = at.min(end);
                if at > from {
                    part(Ink::Comment, from..at);
                }
                if depth > 0 {
                    return Inside::Comment(depth);
                }
                inside = Inside::Code;
                continue;
            }
            Inside::Quote | Inside::Raw(_) | Inside::Marked(..) => {
                let done = quoted(b, &mut at, end, inside);
                if at > from {
                    part(Ink::Quote, from..at);
                }
                if !done {
                    // Texts of Rust go over lines by themselves, those of C only with a backslash.
                    return if inside == Inside::Quote && !rust && !goes_on { Inside::Code } else { inside };
                }
                inside = Inside::Code;
                continue;
            }
            Inside::Code | Inside::Directive => inside = Inside::Code,
        }
        while at < end && b[at].is_ascii_whitespace() {
            at += 1;
        }
        if at >= end {
            return if directive && goes_on { Inside::Directive } else { Inside::Code };
        }
        let from = at;
        let c = b[at];
        let next = b.get(at + 1).copied().filter(|_| at + 1 < end).unwrap_or(0);
        let fresh = std::mem::replace(&mut first, false);
        match c {
            b'/' if next == b'/' => {
                part(Ink::Comment, at..end);
                return if goes_on { Inside::Directive } else { Inside::Code };
            }
            b'/' if next == b'*' => {
                at += 2;
                // Put back together below: the opening belongs to the comment.
                let mut depth = 1u16;
                while at < end && depth > 0 {
                    match b.get(at..(at + 2).min(end)) {
                        Some(b"*/") => (depth, at) = (depth - 1, at + 2),
                        Some(b"/*") if rust => (depth, at) = (depth.saturating_add(1), at + 2),
                        _ => at += 1,
                    }
                }
                part(Ink::Comment, from..at);
                if depth > 0 {
                    return Inside::Comment(depth);
                }
                first = fresh;
            }
            b'#' if fresh && !rust => {
                directive = true;
                at += 1;
                while at < end && matches!(b[at], b' ' | b'\t') {
                    at += 1;
                }
                at = word_end(b, at, end);
                let include = b[from..at].ends_with(b"include");
                part(Ink::Directive, from..at);
                while include && at < end && matches!(b[at], b' ' | b'\t') {
                    at += 1;
                }
                if include && b.get(at) == Some(&b'<') {
                    let to = memchr::memchr(b'>', &b[at..end]).map_or(end, |n| at + n + 1);
                    part(Ink::Quote, at..to);
                    at = to;
                }
            }
            b'#' if rust && matches!(next, b'[' | b'!') => {
                let to = memchr::memchr(b']', &b[at..end]).map_or(end, |n| at + n + 1);
                part(Ink::Directive, at..to);
                at = to;
            }
            b'"' => {
                at += 1;
                let done = quoted(b, &mut at, end, Inside::Quote);
                part(Ink::Quote, from..at);
                if !done && (rust || goes_on) {
                    return Inside::Quote;
                }
            }
            b'\'' => {
                at += 1;
                if rust && next != b'\\' {
                    // A lifetime has no second quote where a character would have it.
                    let len = all[at..end].chars().next().map_or(1, char::len_utf8);
                    if b.get(at + len) == Some(&b'\'') && at + len < end {
                        at += len + 1;
                        part(Ink::Quote, from..at);
                    } else {
                        at = word_end(b, at, end);
                        part(Ink::Keyword, from..at);
                    }
                } else {
                    while at < end && b[at] != b'\'' {
                        at += if b[at] == b'\\' { 2 } else { 1 };
                    }
                    at = (at + 1).min(end);
                    while !all.is_char_boundary(at) {
                        at += 1;
                    }
                    part(Ink::Quote, from..at);
                }
            }
            b'0'..=b'9' => {
                at += 1;
                while at < end && (b[at].is_ascii_alphanumeric() || b[at] == b'_' || b[at] == b'\'' && !rust || b[at] == b'.' && b.get(at + 1).is_some_and(u8::is_ascii_digit) || matches!(b[at], b'+' | b'-') && matches!(b[at - 1], b'e' | b'E') && !b[from..].starts_with(b"0x")) {
                    at += 1;
                }
                part(Ink::Number, from..at);
            }
            _ if is_word(c) => {
                at = word_end(b, at, end);
                let word = &b[from..at];
                match b.get(at).filter(|_| at < end) {
                    Some(b'"') if rust && matches!(word, b"r" | b"br" | b"cr") => {
                        at += 1;
                        inside = Inside::Raw(0);
                    }
                    Some(b'#') if rust && matches!(word, b"r" | b"br" | b"cr") => {
                        let hashes = b[at..end].iter().take_while(|c| **c == b'#').count();
                        if b.get(at + hashes) == Some(&b'"') && at + hashes < end {
                            at += hashes + 1;
                            inside = Inside::Raw(hashes.min(255) as u8);
                        }
                    }
                    Some(b'"') if !rust && matches!(word, b"R" | b"LR" | b"uR" | b"UR" | b"u8R") => {
                        let mark = at + 1;
                        if let Some(n) = memchr::memchr(b'(', &b[mark..end.min(mark + 17)]) {
                            at = mark + n + 1;
                            inside = Inside::Marked(mark as u32, n as u8);
                        }
                    }
                    // `L"text"` is one.
                    Some(b'"' | b'\'') if matches!(word, b"L" | b"u" | b"U" | b"u8" | b"b" | b"c") => {}
                    Some(b'!') if rust && b.get(at + 1) != Some(&b'=') => {
                        at += 1;
                        part(Ink::Directive, from..at);
                        continue;
                    }
                    _ => {}
                }
                if inside != Inside::Code {
                    part(Ink::Quote, from..at);
                } else {
                    part(if KEYWORDS[rust as usize].contains(std::str::from_utf8(word).unwrap_or("")) { Ink::Keyword } else { Ink::Name }, from..at);
                }
            }
            _ => {
                at += match (c, next) {
                    (b'-', b'>') | (b':', b':') => 2,
                    _ => 1,
                };
                part(Ink::Sign, from..at);
            }
        }
    }
}

/// Go to the end of a text, if it is on this line.
fn quoted(b: &[u8], at: &mut usize, end: usize, inside: Inside) -> bool {
    while *at < end {
        let rest = &b[*at..end];
        match inside {
            Inside::Raw(hashes) => {
                if rest[0] == b'"' && rest[1..].iter().take_while(|c| **c == b'#').count() >= hashes as usize {
                    *at += 1 + hashes as usize;
                    return true;
                }
            }
            Inside::Marked(mark, len) => {
                let (mark, len) = (mark as usize, len as usize);
                if rest[0] == b')' && rest.len() > len + 1 && rest[1..1 + len] == b[mark..mark + len] && rest[1 + len] == b'"' {
                    *at += len + 2;
                    return true;
                }
            }
            _ => match rest[0] {
                b'\\' => *at += 1,
                b'"' => {
                    *at += 1;
                    return true;
                }
                _ => {}
            },
        }
        *at += 1;
    }
    *at = end;
    false
}

pub(super) fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$') || b >= 0x80
}

fn word_end(b: &[u8], at: usize, end: usize) -> usize {
    at + b[at..end].iter().take_while(|c| is_word(**c)).count()
}

static KEYWORDS: std::sync::LazyLock<[std::collections::HashSet<&str>; 2]> = std::sync::LazyLock::new(|| {
    [
        "alignas alignof asm auto bool break case catch char char8_t char16_t char32_t class co_await co_return co_yield concept const consteval constexpr constinit const_cast continue decltype default defined delete do double dynamic_cast else enum explicit export extern false final float for friend goto if inline int long mutable namespace new noexcept nullptr operator override private protected public register reinterpret_cast requires return short signed sizeof static static_assert static_cast struct switch template this thread_local throw true try typedef typeid typename union unsigned using virtual void volatile wchar_t while __cdecl __declspec __fastcall __forceinline __inline __int16 __int32 __int64 __int8 __stdcall __thiscall __vectorcall",
        "Self as async await bool break char const continue crate dyn else enum extern f32 f64 false fn for i128 i16 i32 i64 i8 if impl in isize let loop match mod move mut pub ref return self static str struct super trait true type u128 u16 u32 u64 u8 union unsafe use usize where while",
    ]
    .map(|words| words.split_ascii_whitespace().collect())
});

/// The parts of a text of C without comments and directives, by bytes; directives go to `directive`,
/// whole, with the place where they start.
pub(super) fn parts(all: &str, mut directive: impl FnMut(Range<usize>, usize), mut out: impl FnMut(Ink, Range<usize>)) {
    let (mut at, mut inside) = (0, Inside::Code);
    let mut open: Option<usize> = None;
    let mut buffered = vec![];
    let mut seen = 0;
    for line in all.split_inclusive('\n') {
        let range = at..at + line.len();
        at = range.end;
        buffered.clear();
        inside = scan(all, range.clone(), Language::C, inside, |ink, r| {
            if ink != Ink::Comment {
                buffered.push((ink, r));
            }
        });
        if open.is_none() && buffered.first().is_some_and(|p| p.0 == Ink::Directive) {
            open = Some(buffered[0].1.start);
        }
        if let Some(start) = open {
            if inside != Inside::Directive {
                directive(start..range.end, seen);
                open = None;
            }
            continue;
        }
        for (ink, r) in buffered.drain(..) {
            seen += 1;
            out(ink, r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name: &str, all: &str) -> Text {
        Text::new(name, From::File { path: name.into(), changed: false }, all.into())
    }

    /// Each part with the first letter of its ink.
    fn shown(t: &Text, line: u32) -> String {
        t.inks(line).into_iter().map(|(r, ink)| format!("{}{}", format!("{ink:?}").chars().next().unwrap(), &t.line(line)[r])).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn parts_of_c_are_told_apart() {
        let t = text("a.h", "#include <a/b.h> // c\n#define X(a) \\\n  \"y\" + 'z'\nint n = 0x1F; /* one\n * int two\n */ char c = L'\\''; float f = 1.5e+3f;\nauto r = R\"x(a\n)\" int\n)x\" + a->b::c;\n\"open\nint after; // é\n");
        assert_eq!(shown(&t, 1), "D#include Q<a/b.h> C// c");
        assert_eq!(shown(&t, 2), r"D#define NX S( Na S) S\");
        assert_eq!(shown(&t, 3), "Q\"y\" S+ Q'z'");
        assert_eq!(shown(&t, 4), "Kint Nn S= N0x1F S; C/* one");
        assert_eq!(shown(&t, 5), "C * int two");
        assert_eq!(shown(&t, 6), "C */ Kchar Nc S= NL Q'\\'' S; Kfloat Nf S= N1.5e+3f S;");
        assert_eq!(shown(&t, 7), "Kauto Nr S= QR\"x( Qa");
        assert_eq!(shown(&t, 8), "Q)\" int");
        assert_eq!(shown(&t, 9), "Q)x\" S+ Na S-> Nb S:: Nc S;");
        assert_eq!(shown(&t, 11), "Kint Nafter S; C// é");
        assert_eq!((t.count(), t.line(12), t.line(0)), (11, "", ""));
    }

    #[test]
    fn parts_of_rust_are_told_apart() {
        let t = text("a.rs", "#[derive(Debug)] fn f<'a>(x: &'a str) -> char { 'x' }\n/* a /* b */\n still */ let s = \"one\n two\" ;\nlet r = r#\"a \"quoted\" b\n\"# ; let c = '\\n'; println!(\"{}\", 1_000u32 != 2);\nfor i in 0..n {}\n");
        assert_eq!(shown(&t, 1), "D#[derive(Debug)] Kfn Nf S< K'a S> S( Nx S: S& K'a Kstr S) S-> Kchar S{ Q'x' S}");
        assert_eq!(shown(&t, 2), "C/* a /* b */");
        assert_eq!(shown(&t, 3), "C still */ Klet Ns S= Q\"one");
        assert_eq!(shown(&t, 4), "Q two\" S;");
        assert_eq!(shown(&t, 5), "Klet Nr S= Qr#\" Qa \"quoted\" b");
        assert_eq!(shown(&t, 6), "Q\"# S; Klet Nc S= Q'\\n' S; Dprintln! S( Q\"{}\" S, N1_000u32 S! S= N2 S) S;");
        assert_eq!(t.name(7, 12).unwrap().1, "n");
        assert_eq!(shown(&text("a.txt", "int x;"), 1), "");
    }

    #[test]
    fn a_name_is_what_leads_to_it() {
        let t = text("a.cpp", "  x = player->bag.items[3].count + std::max(this->n, f().y) + a[i][2].b;");
        let at = |part: &str| t.name(1, t.line(1).find(part).unwrap() as u32).map(|n| n.1);
        assert_eq!(at("count").as_deref(), Some("player->bag.items[3].count"));
        assert_eq!(at("bag").as_deref(), Some("player->bag"));
        assert_eq!(at("player").as_deref(), Some("player"));
        assert_eq!(at("max").as_deref(), Some("std::max"));
        assert_eq!(at("n,").as_deref(), Some("this->n"));
        assert_eq!(at("y)"), None, "nobody knows what f() gives");
        assert_eq!(at("b;").as_deref(), Some("a[i][2].b"));
        assert_eq!(at("= "), None);
        assert_eq!(t.name(1, 500), None);
    }

    #[test]
    fn files_of_every_kind_become_text_or_a_sentence() {
        assert_eq!(Text::decode(b"\xEF\xBB\xBFa\xC3\xA9").unwrap(), "aé");
        assert_eq!(Text::decode(b"\xFF\xFEa\0\xE9\0").unwrap(), "aé");
        assert_eq!(Text::decode(b"\xFE\xFF\0a\0\xE9").unwrap(), "aé");
        assert_eq!(Text::decode(b"a\xE9").unwrap(), "aé");
        assert!(Text::decode(b"a\0b").is_err());
        assert_eq!(text("a.c", "").count(), 0);
    }

    /// Whatever stands in a file, its parts are in order, in the line and on whole characters.
    #[test]
    fn any_text_is_survived() {
        let bits = ["/*", "*/", "\"", "'", "\\", "\n", "R\"x(", ")x\"", "r#\"", "\"#", "#", "//", "é", "'a", "0x", "1.", "{", "}", "a->", "b", " ", "\r\n", "#define ", "L", "::", "[", "]", "struct ", ";", "(", ")", ",", "typedef ", "union", "*", ":", "enum", "3"];
        let mut seed = 7u32;
        for _ in 0..4000 {
            let all: String = (0..40).map(|_| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); bits[(seed >> 16) as usize % bits.len()] }).collect();
            for name in ["a.cpp", "a.rs"] {
                let t = text(name, &all);
                for l in 1..=t.count() {
                    let mut end = 0;
                    for (r, _) in t.inks(l) {
                        assert!(r.start >= end && r.end > r.start && t.line(l).get(r.clone()).is_some(), "{all:?} {r:?}");
                        end = r.end;
                    }
                    for c in 0..=t.line(l).len() as u32 {
                        t.name(l, c);
                    }
                }
            }
            for d in super::super::declare::declarations(&all).0 {
                assert!(all.get(d.range.clone()).is_some() && d.names.iter().all(|n| all.get(n.clone()).is_some()));
                if let Some(b) = d.body {
                    super::super::declare::members(&all, b);
                }
            }
        }
    }
}
