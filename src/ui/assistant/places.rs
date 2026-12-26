//! Where the assistant's addresses lead, and what is there in words.
use crate::{
    core::{ask::Value, inspect::unseen},
    dbg::moment,
    re::disasm,
    ui::{app::App, doc::Doc, session::{Asking, same_path}},
};
use std::path::{Path, PathBuf};

/// Longest answer of a tool, in characters. Claude Code puts longer ones into a file instead of reading them.
const LONGEST: usize = 24_000;

/// A place in an open document.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    /// Which document, by its place in the list.
    pub doc: usize,
    /// The offset in it.
    pub at: u64,
    /// Its address: that of the program if that has the file loaded, or else the one the file wants.
    pub va: Option<u64>,
}

pub fn memory(app: &App) -> Option<usize> {
    app.docs.iter().position(|d| Some(d.id) == app.debug.memory_doc)
}

/// The file that questions about "the file" mean: the active one, or that of the program while its memory
/// is shown. The memory itself, if there is no other.
pub fn file(app: &App) -> Result<usize, String> {
    let there = |d: &Doc| d.live.is_none();
    if app.doc().is_some_and(there) {
        return Ok(app.active);
    }
    let program = app.debug.view().map(|v| v.main().map_or(v.program.clone(), |m| m.path.clone()));
    let own = app.docs.iter().position(|d| there(d) && d.buffer.path.as_ref().zip(program.as_ref()).is_some_and(|(a, b)| same_path(a, b)));
    own.or_else(|| app.docs.iter().position(there)).or(app.doc().map(|_| app.active)).ok_or("No file is open".into())
}

/// How far the program has a document away from where that would like to be.
pub fn slide(app: &App, doc: usize) -> u64 {
    app.debug.look().on(&app.docs[doc]).slide
}

pub fn spot_of(app: &App, doc: usize, at: u64) -> Spot {
    Spot { doc, at, va: app.docs[doc].va(at).map(|va| va.wrapping_add(slide(app, doc))) }
}

/// Work out an expression, as a user would in the palette.
pub fn value(app: &App, text: &str) -> Result<Value, String> {
    let look = app.debug.look();
    let mut order: Vec<usize> = memory(app).into_iter().chain(file(app)).chain(app.doc().map(|_| app.active)).collect();
    order.dedup();
    let mut why = None;
    // A name with signs in it belongs in quotes, which is easily forgotten.
    let name = !text.contains('"') && text.contains(['!', ':', '?', '@', '$']) && !text.contains(['[', '(', '+', ' ', '=']);
    let quoted = name.then(|| format!("\"{}\"", text.trim()));
    for d in order {
        let asking = Asking::new(&app.docs[d], &look);
        for t in quoted.as_deref().into_iter().chain([text]) {
            match asking.read(t).map_err(|e| e.text).and_then(|a| asking.value(&a)) {
                Ok(v) => return Ok(v),
                Err(e) => _ = why.get_or_insert(e),
            }
        }
    }
    Err(why.map_or("No file is open".into(), |w| format!("`{text}`: {w}")))
}

pub fn number(app: &App, text: &str) -> Result<u128, String> {
    match value(app, text)? {
        Value::Number { v, .. } => Ok(v),
        _ => Err(format!("`{text}` is not a number")),
    }
}

pub fn address(app: &App, text: &str) -> Result<u64, String> {
    u64::try_from(number(app, text)?).map_err(|_| format!("`{text}` is too large for an address"))
}

/// The document that has an address of the program or, without one, of a file.
pub fn locate(app: &App, va: u64) -> Option<Spot> {
    let look = app.debug.look();
    let first: Vec<usize> = memory(app).into_iter().chain((!app.docs.is_empty()).then_some(app.active)).collect();
    let all = || first.iter().copied().chain((0..app.docs.len()).filter(|i| !first.contains(i)));
    let there = all().find_map(|i| {
        let d = &app.docs[i];
        let at = match &d.image {
            Some(image) => image.va_to_offset(va.wrapping_sub(look.on(d).slide)),
            // Bytes without addresses are counted from the start.
            None => (i == app.active && va < d.len()).then_some(va),
        }?;
        Some(Spot { doc: i, at, va: d.image.is_some().then_some(va) })
    });
    // Somebody may still go by the addresses in the file, though the program has it elsewhere.
    there.or_else(|| {
        all().find_map(|i| {
            let slide = look.on(&app.docs[i]).slide;
            let at = app.docs[i].image.as_ref().filter(|_| slide != 0)?.va_to_offset(va)?;
            Some(Spot { doc: i, at, va: Some(va.wrapping_add(slide)) })
        })
    })
}

/// What a tool's `at` means. Without one, the user's cursor.
pub fn spot(app: &App, text: Option<&str>) -> Result<Spot, String> {
    let text = text.unwrap_or_default().trim();
    if text.is_empty() {
        let d = app.doc().ok_or("No file is open")?;
        return Ok(spot_of(app, app.active, d.focus().start));
    }
    if let Some(o) = text.strip_prefix("offset:") {
        let at = u64::from_str_radix(o.trim().trim_start_matches("0x"), 16).map_err(|_| format!("`{o}` is not an offset. Write it like offset:0x200"))?;
        let doc = file(app)?;
        return if at < app.docs[doc].len() { Ok(spot_of(app, doc, at)) } else { Err(format!("{} ends at offset 0x{:X}", app.docs[doc].name, app.docs[doc].len())) };
    }
    let va = address(app, text)?;
    locate(app, va).ok_or_else(|| format!("0x{va:X} is in no open file{}", if app.debug.view().is_some_and(|v| v.alive()) { " and in no memory of the program that can be read" } else { "" }))
}

/// Its name, if it has one.
pub fn name(app: &App, s: &Spot) -> Option<String> {
    let d = &app.docs[s.doc];
    d.image.as_ref()?.locate(d.va(s.at)?)
}

/// The folder of the user, whose name is nobody else's business.
fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).filter(|h| h.components().count() > 1)
}

/// A path as the service gets it, with `~` for the folder of the user.
pub fn path(p: &Path) -> String {
    match home().and_then(|h| Some(p.strip_prefix(h).ok()?.to_path_buf())) {
        Some(rest) => clean(&Path::new("~").join(rest).display().to_string()),
        None => clean(&p.display().to_string()),
    }
}

/// And back.
pub fn unpath(text: &str) -> PathBuf {
    let rest = text.strip_prefix("~\\").or_else(|| text.strip_prefix("~/"));
    rest.and_then(|r| Some(home()?.join(r))).unwrap_or_else(|| text.into())
}

/// A place in words, such as `check+12 (0x140001012)`.
pub fn called(app: &App, s: &Spot) -> String {
    let number = s.va.map_or_else(|| format!("offset 0x{:X}", s.at), |va| format!("0x{va:X}"));
    // Names of a module come a little after the program does.
    let module = || {
        let (v, va) = app.debug.view().filter(|v| v.alive()).zip(s.va)?;
        let m = v.modules.iter().find(|m| va.wrapping_sub(m.base) < m.size)?;
        let file = app.docs.iter().filter(|d| d.live.is_none() && d.buffer.path.as_ref().is_some_and(|p| same_path(p, &m.path))).find_map(|d| d.image.as_ref());
        file.and_then(|i| i.locate(va - m.base + i.base)).or_else(|| Some(format!("{}+{:X}", m.name, va - m.base)))
    };
    name(app, s).or_else(module).map_or(number.clone(), |n| format!("{} ({number})", clean(&n)))
}

/// Bytes from a place on: those of the program, or else of the file. Fewer where that ends.
pub fn bytes(app: &App, s: &Spot, n: usize) -> Vec<u8> {
    let d = &app.docs[s.doc];
    if d.live.is_some() && let Some((m, va)) = app.debug.memory().zip(s.va) {
        return read(&*m, va, n);
    }
    d.buffer.view().slice(s.at..(s.at + n as u64).min(d.len())).into_owned()
}

pub fn read(m: &dyn crate::dbg::Memory, va: u64, n: usize) -> Vec<u8> {
    let mut b = vec![0; n];
    let got = m.read(va, &mut b);
    b.truncate(got);
    b
}

/// What a number may mean, if it leads anywhere: a name, and a text that is there.
pub fn meaning(app: &App, v: u64) -> String {
    let Some(s) = locate(app, v).filter(|_| v > 0xFFFF) else { return String::new() };
    let mut out = name(app, &s).map_or(String::new(), |n| format!(" {}", clean(&n)));
    let read = |va: u64, b: &mut [u8]| {
        let got = bytes(app, &Spot { at: s.at + (va - v), va: Some(va), ..s }, b.len());
        b[..got.len()].copy_from_slice(&got);
        got.len()
    };
    if let Some((t, more)) = moment::text(&read, v, 80) {
        out += &format!(" -> {t:?}{}", if more { "…" } else { "" });
    }
    out
}

/// Instructions from a place on.
pub fn listing(app: &App, s: &Spot, count: usize) -> String {
    let d = &app.docs[s.doc];
    let slide = slide(app, s.doc);
    let mut out = String::new();
    for i in disasm::disassemble(d.buffer.view(), d.image.as_ref(), d.mode(), s.at, count) {
        if let Some(l) = &i.label {
            out += &format!("{l}:\n");
        }
        let point = d.points.iter().find(|p| p.at == i.offset && p.watch.is_none()).map_or(' ', |p| if p.on { '*' } else { 'o' });
        out += &format!("{}{point}{:X}  {}", if d.next == Some(i.offset) { ">" } else { " " }, i.va.wrapping_add(slide), i.text());
        let note = d.know.notes.get(&i.offset).map(|n| n.replace('\n', " "));
        for c in note.iter().chain(i.comment.as_ref()) {
            out += &format!("  ; {c}");
        }
        out.push('\n');
    }
    out
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

/// Bytes to say yes to. If they are too many to show it says so.
pub fn shown(b: &[u8]) -> String {
    const MOST: usize = 256;
    if b.len() > MOST { format!("{} … and {} more bytes that are not shown", hex(&b[..MOST]), b.len() - MOST) } else { hex(b) }
}

pub fn dump(b: &[u8], from: u64) -> String {
    let row = |(i, r): (usize, &[u8])| {
        let text: String = r.iter().map(|&c| if (0x20..0x7F).contains(&c) { c as char } else { '.' }).collect();
        format!("{:X}  {:<47}  {text}\n", from.wrapping_add(i as u64 * 16), hex(r))
    };
    b.chunks(16).enumerate().map(row).collect()
}

/// No longer than whoever asked can take.
pub fn fit(mut text: String) -> String {
    if text.len() > LONGEST {
        text.truncate(text.floor_char_boundary(LONGEST));
        text += "\n… cut off here. Ask for less at once, or go on further along";
    }
    text
}

/// The same text with everything that cannot be seen made visible, but for its lines and tabs. What the user cannot
/// see in a comment or a name must not be said to the assistant behind their back.
pub fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut all = text.chars().peekable();
    while let Some(c) = all.next() {
        match c {
            '\n' | '\t' => out.push(c),
            '\r' if all.peek() == Some(&'\n') => out.push(c),
            c if unseen(c) => out += &format!("\\u{{{:X}}}", c as u32),
            c => out.push(c),
        }
    }
    out
}

/// A text to say yes to: all of it, with everything that could hide a part made visible.
pub fn whole(text: &str) -> String {
    const MOST: usize = 8000;
    let (mut out, mut all) = (String::new(), text.chars().take(MOST).peekable());
    while let Some(c) = all.next() {
        let mut n = 1;
        while matches!(c, ' ' | '\n') && all.next_if_eq(&c).is_some() {
            n += 1;
        }
        match c {
            ' ' if n > 16 => out += &format!(" ({n} spaces) "),
            '\n' if n > 2 => out += &format!("\n({n} line breaks)\n"),
            ' ' | '\n' => out.extend(std::iter::repeat_n(c, n)),
            c if unseen(c) || c.is_whitespace() => out += &format!("\\u{{{:X}}}", c as u32),
            c => out.push(c),
        }
    }
    let more = text.chars().count().saturating_sub(MOST);
    if more > 0 { format!("{out} … and {more} more characters that are not shown") } else { out }
}

/// A name that somebody else chose and that is about to be used just as it is shown.
pub fn named(text: &str) -> Result<String, String> {
    if text.trim().chars().count() > 300 { Err("This is too long. Use at most 300 characters".into()) } else { Ok(clean(text.trim())) }
}

/// A text by somebody else on one line, without anything that could make it look like something it is not.
pub fn clean(text: &str) -> String {
    let mut out: String = text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter(|c| !unseen(*c)).take(300).collect();
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_hides_in_what_is_agreed_to() {
        assert_eq!(whole("a  b\n  c"), "a  b\n  c");
        let t = whole(&format!("--help{}--real", " ".repeat(300)));
        assert_eq!(t, "--help (300 spaces) --real");
        assert_eq!(whole("a\u{202E}b\tc\u{3164}"), "a\\u{202E}b\\u{9}c\\u{3164}");
        assert_eq!(visible("a\u{202E}b\r\n\tc\rd\u{E0041}"), "a\\u{202E}b\r\n\tc\\u{D}d\\u{E0041}");
        assert_eq!(whole("a\n\n\n\n\nb"), "a\n(5 line breaks)\nb");
        assert!(whole(&"é".repeat(9000)).ends_with("and 1000 more characters that are not shown"));
        assert!(shown(&[0; 300]).ends_with("and 44 more bytes that are not shown") && named(&"x".repeat(301)).is_err());
    }
}
