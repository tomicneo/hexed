//! Lengths and offsets that exactly account for the data they describe.
use super::{Input, Insight, Suggestion, Win, insight, textual};
use crate::core::{buffer::Snapshot, inspect};
use std::ops::Range;

/// Longest text a prefix is believed to describe.
const LONGEST: usize = 4096;
/// Strings followed in each direction.
const EACH: usize = 64;

pub fn detect(input: &Input, w: &Win, out: &mut Vec<Insight>) {
    out.extend(strings(w));
    if out.is_empty() && !w.picked {
        out.extend(chain(input.snap, w));
        if !w.mapped {
            out.extend(offset(input.snap, w));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Prefix {
    Int(usize, bool),
    Leb,
}

#[derive(Clone, Debug)]
struct Text {
    at: usize,
    body: Range<usize>,
    wide: bool,
    /// How much the match proves, compared to a length that cannot be anything else.
    worth: f32,
}

impl Prefix {
    fn read(self, w: &Win, i: usize) -> Option<(usize, usize)> {
        match self {
            Prefix::Int(n, le) => Some((w.uint(i, n, le)? as usize, n)),
            Prefix::Leb => inspect::uleb(w.b.get(i..)?).filter(|v| v.1 > 1 && v.0 >= 128).map(|(v, n)| (v as usize, n)),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Prefix::Int(1, _) => "u8",
            Prefix::Int(2, true) => "u16",
            Prefix::Int(2, false) => "big-endian u16",
            Prefix::Int(_, true) => "u32",
            Prefix::Int(_, false) => "big-endian u32",
            Prefix::Leb => "LEB128",
        }
    }

    fn source(self) -> &'static str {
        match self {
            Prefix::Int(1, _) => "u8",
            Prefix::Int(2, true) => "le u16",
            Prefix::Int(2, false) => "be u16",
            Prefix::Int(_, true) => "le u32",
            Prefix::Int(_, false) => "be u32",
            Prefix::Leb => "uleb128",
        }
    }

    /// Text at `i` whose length is stored here and stops where the length says.
    fn parse(self, w: &Win, i: usize) -> Option<Text> {
        let t = self.fits(w, i)?;
        let step = 1 + t.wide as usize;
        let last = &w.b[t.body.end - step..t.body.end];
        let ended = last.iter().all(|&c| c == 0);
        let next = w.b.get(t.body.end..t.body.end + step);
        let more = next.is_some_and(|n| textual(n[0]) && n[1..].iter().all(|&c| c == 0));
        // Small numbers often precede C strings, import hints for one.
        let c_string = (w.mapped || matches!(self, Prefix::Int(1 | 2, _))) && !t.wide && (ended || next == Some(&[0]) && self.fits(w, t.body.end).is_none());
        // Character tables count upwards, prefix included.
        let body = &w.b[t.body.clone()];
        let run = body.windows(1 + step).filter(|p| p[step].wrapping_sub(p[0]) == 1).count();
        let words = body.iter().filter(|c| c.is_ascii_alphanumeric() || **c >= 0x80).count();
        // Tables of wide values look like one letter over and over.
        let varied = body.iter().filter(|c| **c != 0 && **c != body[0]).count() > 0;
        if !varied || run * step * 2 > body.len() || words * step * 2 < body.len() {
            return None;
        }
        let t = Text { worth: if c_string { t.worth * 0.4 } else { t.worth }, ..t };
        (ended || !more || self.fits(w, t.body.end).is_some_and(|n| n.body.len() >= 3)).then_some(t)
    }

    fn fits(self, w: &Win, i: usize) -> Option<Text> {
        let (n, head) = self.read(w, i)?;
        if n == 0 || n > LONGEST {
            return None;
        }
        let from = i + head;
        // The first character settles most candidates.
        let first = *w.b.get(from)?;
        if !textual(first) && first < 0xC2 {
            return None;
        }
        // A printable low byte may just as well be a character of the text around it.
        let character = match self {
            Prefix::Int(1, _) => textual(w.b[i]),
            Prefix::Int(n, true) => textual(w.b[i]) && i > 0 && (textual(w.b[i - 1]) || {
                // In UTF-16 every other byte is zero. A letter may also come first, after the
                // terminator of the text before.
                let before = i.checked_sub(2).map(|p| [w.b[p], w.b[p + 1]]);
                w.b[i + 1] == 0 && w.b.get(from + 1) == Some(&0) && before.is_some_and(|b| b[1] == 0 && (textual(b[0]) || n == 2 && b[0] == 0))
            }),
            Prefix::Int(_, false) => textual(w.b[from - 1]),
            Prefix::Leb => false,
        };
        // Eight bits of evidence are not enough for a short run of odd characters.
        let odd = |b: &[u8]| b.iter().filter(|c| !c.is_ascii_alphanumeric() && !b" _-./\\:".contains(c) && c.is_ascii()).count() * 8 > b.len();
        let doubtful = character || matches!(self, Prefix::Int(1, _) | Prefix::Leb) && n < 12 && w.b.get(from..from + n).is_some_and(odd);
        let worth = if doubtful { 0.0 } else { 1.0 };
        if w.b.get(from + 1) == Some(&0) && n > 1 {
            // UTF-16, counted in characters or in bytes.
            return [n * 2, n].into_iter().filter(|b| b % 2 == 0 && *b >= 6).find_map(|bytes| {
                let body = w.b.get(from..from + bytes)?;
                let chars = body.chunks_exact(2);
                let zero = body[bytes - 2] == 0 && body[bytes - 1] == 0;
                let ok = chars.take(bytes / 2 - zero as usize).all(|c| c[1] == 0 && textual(c[0]));
                let more = w.b.get(from + bytes..from + bytes + 2).is_some_and(|c| c[1] == 0 && textual(c[0]));
                (ok && !more).then_some(Text { at: i, body: from..from + bytes, wide: true, worth })
            });
        }
        let body = w.b.get(from..from + n)?;
        let body = body.strip_suffix(&[0]).unwrap_or(body);
        let ok = !body.is_empty() && body.iter().all(|&c| textual(c) || c >= 0x80) && (body.is_ascii() || std::str::from_utf8(body).is_ok());
        ok.then_some(Text { at: i, body: from..from + n, wide: false, worth })
    }
}

fn strings(w: &Win) -> Option<Insight> {
    let cur = w.cur;
    // Text touching the cursor starts here.
    let back = |ok: fn(u8) -> bool| cur - w.b[..cur].iter().rev().take(LONGEST).take_while(|&&c| ok(c)).count();
    let starts = [back(textual), back(|c| textual(c) || c >= 0x80)];
    let other = !w.le;
    let kinds = [Prefix::Int(4, w.le), Prefix::Int(4, other), Prefix::Int(2, w.le), Prefix::Int(2, other), Prefix::Int(1, true), Prefix::Leb];
    let mut best: Option<(Prefix, Vec<Text>, usize)> = None;
    for k in kinds {
        // Loaded sections use the byte order of the processor, and rarely Pascal strings.
        if w.mapped && matches!(k, Prefix::Int(_, le) if le != w.le) {
            continue;
        }
        let head = if let Prefix::Int(n, _) = k { n } else { 2 };
        let on_prefix = (0..head).filter_map(|d| cur.checked_sub(d));
        let before_text = starts.into_iter().flat_map(|s| [s.checked_sub(head), (s + 1).checked_sub(head)]).flatten();
        // UTF-16 text has a zero in every other byte.
        let wide = w.b[..cur + 1].rchunks_exact(2).take(256).take_while(|c| textual(c[0]) && c[1] == 0 || c[0] == 0 && textual(c[1])).count();
        let before_wide = (1..3).filter_map(|d| (cur + d).checked_sub(wide * 2 + head).filter(|_| wide > 1));
        for i in on_prefix.chain(before_text).chain(before_wide) {
            // A length that is itself printable hides where the text really starts.
            let mut t = k.parse(w, i);
            for _ in 0..EACH {
                match t {
                    Some(ref p) if p.body.end <= cur => t = k.parse(w, p.body.end),
                    _ => break,
                }
            }
            let Some(t) = t.filter(|t| t.body.end > cur) else { continue };
            let chars = t.body.len() >> t.wide as usize;
            let all = neighbours(k, w, t.clone());
            let worth: f32 = all.iter().filter(|t| t.body.len() >> t.wide as usize >= 3).map(|t| t.worth).sum();
            let alone = t.worth == 1.0 && chars >= 5 && !(w.mapped && k == Prefix::Int(1, true));
            // Inside plain text any character "leads" to another one, which is worth nothing.
            let all = if all.len() >= 3 && worth >= 1.5 && worth * 3.0 >= all.len() as f32 {
                all
            } else if alone {
                vec![t.clone()]
            } else {
                continue;
            };
            let here = all.iter().position(|x| x.at == t.at).unwrap_or(0);
            if best.as_ref().is_none_or(|b| all.len() > b.1.len()) {
                best = Some((k, all, here));
            }
        }
    }
    let (k, all, here) = best?;
    let t = &all[here];
    let chars = t.body.len() >> t.wide as usize;
    let more = if here >= EACH || all.len() - here > EACH { "+" } else { "" };
    let encoding = if t.wide { "UTF-16 " } else { "" };
    if all.len() >= 3 {
        let r = all[0].at..all[all.len() - 1].body.end;
        let place = if here >= EACH { "This entry".into() } else { format!("Entry {here}") };
        let detail = format!("{place} is {chars} characters; each {} length ends exactly at the next one", k.label());
        let packed = all.windows(2).all(|p| p[0].body.end == p[1].at);
        let action = if packed && !t.wide {
            let source = format!("struct Str {{\n    {} len;\n    char text[len];\n}}\n\nStr items[{}];\n", k.source(), all.len());
            ("Apply template", Suggestion::Template { base: w.off(r.start), source })
        } else {
            ("Select text", Suggestion::Select(w.span(t.body.clone())))
        };
        return Some(insight("layout.strings", format!("{}{more} length-prefixed {encoding}strings", all.len()), detail, w.span(r), 0.96, Some(action)));
    }
    let detail = format!("{} at {:X} is exactly the length of the text after it", k.label(), w.off(t.at));
    let confidence = match k {
        Prefix::Int(1, _) if chars < 8 => 0.75,
        Prefix::Int(1, _) => 0.85,
        _ => 0.93,
    };
    Some(insight("layout.string", format!("Length-prefixed {encoding}string, {chars} characters"), detail, w.span(t.at..t.body.end), confidence, Some(("Select text", Suggestion::Select(w.span(t.body.clone()))))))
}

/// Strings of the same kind directly before and after `t`, allowing zero padding to 4 bytes.
fn neighbours(k: Prefix, w: &Win, t: Text) -> Vec<Text> {
    let pad = |i: usize| (0..4).map(move |p| i + p).take_while(move |&j| j == i || w.b.get(j - 1) == Some(&0));
    let mut before = vec![];
    let mut first = t.at;
    while before.len() < EACH {
        // The previous one must end here, which fixes its length for every possible start.
        let hit = (2..260).map_while(|d| first.checked_sub(d)).find_map(|i| {
            let (n, head) = k.read(w, i)?;
            (n > 0 && i + head + n <= first && first - (i + head + n) < 4 || i + head + n * 2 == first).then(|| k.parse(w, i)).flatten().filter(|p| pad(p.body.end).any(|e| e == first))
        });
        let Some(p) = hit else { break };
        first = p.at;
        before.push(p);
    }
    before.reverse();
    let mut end = t.body.end;
    before.push(t);
    for _ in 0..EACH {
        let Some(n) = pad(end).find_map(|i| k.parse(w, i)) else { break };
        end = n.body.end;
        before.push(n);
    }
    before
}

/// How a run of blocks stores its sizes.
#[derive(Clone, Copy)]
struct Shape {
    /// Position and width of the length.
    len_at: u64,
    width: usize,
    le: bool,
    /// Added to the stored length to get the size of the whole block.
    extra: u64,
    /// Position of a four-character tag, if there is one.
    tag_at: Option<u64>,
    align: u64,
}

const SHAPES: &[(u64, u64, Option<u64>, u64)] = &[
    // PNG, MP4, RIFF and AIFF, tag and full size, then plain ones.
    (0, 12, Some(4), 1),
    (0, 0, Some(4), 1),
    (4, 8, Some(0), 2),
    (4, 8, Some(0), 1),
    (4, 0, Some(0), 1),
    (4, 0, None, 1),
    (4, 8, None, 1),
    (0, 0, None, 1),
    (0, 4, None, 1),
    (0, 0, None, 8),
    (0, 4, None, 4),
];

/// Blocks that lead from one to the next and stop exactly where the data does.
fn chain(snap: &Snapshot, w: &Win) -> Option<Insight> {
    let slot = w.slot(4)?;
    for (k, start) in [Some(slot), slot.checked_sub(4)].into_iter().enumerate() {
        let Some(start) = start else { continue };
        // Without tags there are only the sizes to go by, and code and tables have plenty of
        // small numbers that lead to each other.
        for &(len_at, extra, tag_at, align) in SHAPES.iter().filter(|s| !w.mapped || s.2.is_some()) {
            for le in [w.le, !w.le] {
                let s = Shape { len_at, width: 4, le, extra, tag_at, align };
                // The cursor must be on the header, not in the payload.
                if k == 1 && len_at == 0 && tag_at.is_none() {
                    continue;
                }
                if let Some((sizes, open)) = s.walk(snap, w.off(start), w.bounds.end) {
                    // In a table of small numbers every entry seems to lead to another.
                    let anywhere = |k: u64| k < sizes[0] && s.walk(snap, w.off(start) + k, w.bounds.end).is_some_and(|o| o.0.len() >= 8);
                    if tag_at.is_none() && [4, 8, 12, 16].into_iter().any(anywhere) {
                        continue;
                    }
                    let size = sizes[0];
                    let at = w.off(start);
                    let title = match tag_at.map(|t| snap.slice(at + t..at + t + 4)) {
                        Some(t) => format!("Chunk {:?}, {size} bytes", String::from_utf8_lossy(&t)),
                        None => format!("Size-prefixed block, {size} bytes"),
                    };
                    let end = if open { String::new() } else { format!(" and end exactly at {:X}", at + sizes.iter().sum::<u64>()) };
                    let detail = format!("{}{} blocks follow each other by size{end}", sizes.len(), if open { "+" } else { "" });
                    let action = ("Next block", Suggestion::Goto(at + size));
                    return Some(insight("layout.block", title, detail, at..at + size, if tag_at.is_some() { 0.96 } else { 0.8 }, Some(action)));
                }
            }
        }
    }
    None
}

impl Shape {
    /// Sizes of the blocks from `at`, and whether the walk stopped at its limit.
    fn walk(self, snap: &Snapshot, at: u64, end: u64) -> Option<(Vec<u64>, bool)> {
        let (mut pos, mut sizes) = (at, vec![]);
        let head = 8.min(self.len_at + self.width as u64 + 4);
        while pos < end && sizes.len() < 256 {
            let h = snap.slice(pos..pos + 8);
            let done = h.iter().all(|&b| b == 0) && sizes.len() >= 4 && snap.slice(pos..end.min(pos + 4096)).iter().all(|&b| b == 0);
            if done {
                break;
            }
            let n = super::uint(h.get(self.len_at as usize..self.len_at as usize + self.width)?, self.le)?;
            let tag = self.tag_at.map(|t| h.get(t as usize..t as usize + 4));
            if let Some(t) = tag
                && !t?.iter().all(|&c| c.is_ascii_alphanumeric() || c == b' ' || c == b'_')
            {
                return None;
            }
            let size = (n.checked_add(self.extra)?).next_multiple_of(self.align);
            // Without a tag, an empty block is indistinguishable from zeroes.
            if size < head.max(self.extra) || size > end - pos || self.tag_at.is_none() && n < 8 {
                return None;
            }
            sizes.push(size);
            pos += size;
        }
        let varied = sizes.iter().any(|s| *s != sizes[0]);
        let open = sizes.len() == 256;
        if sizes.is_empty() {
            return None;
        }
        let enough = if self.tag_at.is_some() { sizes.len() >= 2 } else {
            let mut order = sizes.clone();
            order.sort_unstable();
            // A first block out of all proportion is a stray number that happened to land well.
            varied && order[0] >= 12 && sizes[0] <= 64 * order[order.len() / 2] && sizes.len() >= 8
        };
        enough.then_some((sizes, open))
    }
}

/// Four bytes or more, so a hit is not a coincidence.
const MAGIC: &[(&str, &[u8])] = &[
    ("a PNG image", b"\x89PNG\r\n\x1A\n"),
    ("a ZIP entry", b"PK\x03\x04"),
    ("an ELF file", b"\x7FELF"),
    ("a RIFF container", b"RIFF"),
    ("an Ogg stream", b"OggS\0"),
    ("a 7-Zip archive", b"7z\xBC\xAF\x27\x1C"),
    ("an xz stream", b"\xFD7zXZ\0"),
    ("a Zstandard frame", b"\x28\xB5\x2F\xFD"),
    ("a cabinet", b"MSCF\0\0\0\0"),
    ("a PDF document", b"%PDF-1."),
    ("a SQLite database", b"SQLite format 3\0"),
    ("a JPEG image", b"\xFF\xD8\xFF\xE0"),
    ("a DDS texture", b"DDS \x7C\0\0\0"),
    ("a TrueType table directory", b"\0\x01\0\0\0"),
];

/// File offsets whose target proves them right.
fn offset(snap: &Snapshot, w: &Win) -> Option<Insight> {
    let len = snap.len();
    let big = |le: bool| if le { "" } else { "big-endian " };
    for (n, le) in [(4, w.le), (4, !w.le), (8, w.le), (8, !w.le)] {
        let slot = w.slot(4)?;
        let v = w.uint(slot, n, le)?;
        let next = w.uint(slot + n, n, le);
        let prev = slot.checked_sub(n).and_then(|i| w.uint(i, n, le));
        let ends = |off: u64, size: u64| off >= 16 && size >= 16 && off > w.off(slot) && off.checked_add(size) == Some(len);
        let pair = if next.is_some_and(|s| ends(v, s)) {
            Some((v, slot..slot + 2 * n, "The size after it reaches"))
        } else if prev.is_some_and(|o| ends(o, v)) {
            Some((prev?, slot - n..slot + n, "Offset plus size reaches"))
        } else if prev.is_some_and(|s| ends(v, s)) {
            Some((v, slot - n..slot + n, "The size before it reaches"))
        } else {
            None
        };
        if let Some((off, r, how)) = pair {
            return Some(insight("layout.offset", format!("Offset and size of the block at {off:X}"), format!("{how} exactly the end of the file, as {}u{}", big(le), n * 8), w.span(r), 0.95, Some(("Follow", Suggestion::Goto(off)))));
        }
        if v >= 16 && v < len {
            let b = snap.slice(v..v + 16);
            if let Some((name, _)) = MAGIC.iter().take(13).find(|m| b.starts_with(m.1)) {
                return Some(insight("layout.offset", format!("Offset of {name}"), format!("{}u{} {v:X} lands on its signature", big(le), n * 8), w.span(slot..slot + n), 0.95, Some(("Follow", Suggestion::Goto(v)))));
            }
        }
    }
    None
}
