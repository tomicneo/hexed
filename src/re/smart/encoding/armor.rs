//! Binary data written as text: base64, hex and ASCII85.
use super::{Ctx, Payload, Suggestion, distinct, insight, payload, quote, size, text};
use crate::re::smart::Insight;
use std::ops::Range;

/// How far a run is followed each way.
const REACH: usize = 64 << 10;
/// Most decoded bytes put on the clipboard as hex.
const COPY: usize = 64 << 10;

/// Characters of an encoded run, with the file range they came from.
struct Run {
    chars: Vec<u8>,
    range: Range<usize>,
    wide: bool,
}

pub fn detect(ctx: &Ctx, out: &mut Vec<Insight>) {
    let (b, at, base) = ctx.window(REACH as u64, REACH as u64);
    let end = if ctx.selected { b.len().min(at + ctx.len()) } else { b.len() };
    let b = &b[..end];
    let first = b[at];
    if !(0x21..0x7F).contains(&first) && !(first == 0 && at > 0) {
        return;
    }
    let found = hex_text(ctx, b, at, base).or_else(|| base64(ctx, b, at, base)).or_else(|| ascii85(b, at, base));
    out.extend(found);
}

/// The run of `ok` characters around `at`, in ASCII or UTF-16LE. A selection starts its own run.
fn run(ctx: &Ctx, b: &[u8], at: usize, ok: impl Fn(u8) -> bool) -> Option<Run> {
    let lo = if ctx.selected { at } else { 0 };
    let wide_at = |i: usize| b.get(i).is_some_and(|&c| ok(c)) && b.get(i + 1) == Some(&0);
    let wide = [at, at.wrapping_sub(1)].into_iter().find(|&i| i >= lo && i < b.len() && wide_at(i) && (wide_at(i + 2) || i >= lo + 2 && wide_at(i - 2)));
    if let Some(i) = wide {
        let start = (0..=(i - lo) / 2).map(|n| i - n * 2).take_while(|&i| wide_at(i)).last()?;
        let end = (i..b.len()).step_by(2).take_while(|&i| wide_at(i)).last()? + 2;
        return Some(Run { chars: b[start..end].iter().step_by(2).copied().collect(), range: start..end, wide: true });
    }
    if !ok(b[at]) {
        return None;
    }
    let start = b[lo..at].iter().rposition(|&c| !ok(c)).map_or(lo, |i| lo + i + 1);
    let end = b[at..].iter().position(|&c| !ok(c)).map_or(b.len(), |i| at + i);
    Some(Run { chars: b[start..end].to_vec(), range: start..end, wide: false })
}

fn copy(data: &[u8], p: Option<&Payload>) -> Option<(&'static str, Suggestion)> {
    match p.and_then(|p| p.text.clone()) {
        Some(t) => Some(("Copy decoded text", Suggestion::Copy(t))),
        None => (data.len() <= COPY).then(|| ("Copy as hex", Suggestion::Copy(super::hex_string(data)))),
    }
}

fn describe(what: &str, r: &Run, base: u64, data: &[u8], p: Option<&Payload>, confidence: f32) -> Insight {
    let range = base + r.range.start as u64..base + r.range.end as u64;
    let title = match p {
        Some(p) => format!("{what} of {} {}", if p.kind.starts_with("ELF") { "an" } else { "a" }, p.kind).replace("of a text", "text").replace("of a UTF-16 text", "UTF-16 text"),
        None => format!("{what} data"),
    };
    let detail = match p.and_then(|p| p.text.as_ref()) {
        Some(t) => format!("{} characters decode to {}", r.chars.len(), quote(t)),
        None => format!("{} characters decode to {}, starting {}", r.chars.len(), size(data.len() as u64), super::hex(&data[..data.len().min(8)])),
    };
    insight("encoded-text", title, detail, range, confidence, copy(data, p))
}

fn sextet(c: u8) -> Option<u32> {
    Some(match c {
        b'A'..=b'Z' => c - b'A',
        b'a'..=b'z' => c - b'a' + 26,
        b'0'..=b'9' => c - b'0' + 52,
        b'+' | b'-' => 62,
        b'/' | b'_' => 63,
        _ => return None,
    } as u32)
}

/// Decode either alphabet. `None` if malformed.
pub fn unbase64(s: &[u8]) -> Option<Vec<u8>> {
    let body = s.iter().rposition(|&c| c != b'=')? + 1;
    let pads = s.len() - body;
    let mut out = Vec::with_capacity(body * 3 / 4);
    let (mut acc, mut n) = (0u32, 0);
    for &c in &s[..body] {
        acc = acc << 6 | sextet(c)?;
        n += 1;
        if n % 4 == 0 {
            out.extend(&acc.to_be_bytes()[1..]);
            acc = 0;
        }
    }
    // Leftover bits must be zero, as every encoder leaves them.
    match (n % 4, pads) {
        (0, 0) => {}
        (2, 0 | 2) if acc & 15 == 0 => out.push((acc >> 4) as u8),
        (3, 0 | 1) if acc & 3 == 0 => out.extend([(acc >> 10) as u8, (acc >> 2) as u8]),
        _ => return None,
    }
    Some(out)
}

fn base64(ctx: &Ctx, b: &[u8], at: usize, base: u64) -> Option<Insight> {
    let alphabet = |c: u8| sextet(c).is_some() || c == b'=';
    let mut r = run(ctx, b, at, alphabet)?;
    // Trim a leading `name=`.
    let step = 1 + r.wide as usize;
    let lead = r.chars.iter().position(|&c| sextet(c).is_some())?;
    let last = r.chars.len();
    let eq = r.chars[lead..last].iter().rposition(|&c| sextet(c).is_some()).and_then(|e| r.chars[lead..lead + e].iter().rposition(|&c| c == b'='));
    let from = lead + eq.map_or(0, |e| e + 1);
    if from >= last {
        return None;
    }
    r.chars = r.chars[from..last].to_vec();
    r.range = r.range.start + from * step..r.range.start + last * step;
    if !r.range.contains(&at) || r.chars.len() < 12 {
        return None;
    }
    if !r.wide {
        join_lines(b, &mut r);
    }
    let c = &r.chars;
    let count = |f: fn(&u8) -> bool| c.iter().filter(|c| f(c)).count();
    let (upper, lower, digit) = (count(u8::is_ascii_uppercase), count(u8::is_ascii_lowercase), count(u8::is_ascii_digit));
    // Alphabets and digit tables count up.
    let table = c.windows(10).any(|w| w.windows(2).all(|p| p[1] == p[0] + 1));
    if upper == 0 || lower == 0 && digit == 0 || distinct(c) < 8 || table {
        return None;
    }
    let url = count(|c| matches!(c, b'-' | b'_')) > 0;
    if url && count(|c| matches!(c, b'+' | b'/')) > 0 {
        return None;
    }
    // Names and paths use the same characters; encoded data does not read like language.
    let bits = text::bits(&c[..c.len().min(4096)]);
    let data = unbase64(c)?;
    let p = payload(&data);
    let what = if url { "Base64url" } else { "Base64" };
    let padded = c.ends_with(b"=");
    let confidence = match &p {
        Some(p) if p.text.is_some() && c.len() < 16 => 0.8,
        Some(_) => 0.97,
        None if c.len() < 24 || bits < 5.6 || digit == 0 || lower == 0 => return None,
        None if padded && c.len() % 4 == 0 => 0.9,
        None if c.len() % 4 == 0 && c.len() >= 40 && !url && bits > 6.0 => 0.75,
        None => return None,
    };
    // Coverage stops at the window, so the size would be wrong.
    let cut = r.range.start == 0 && base > 0 || r.range.end == b.len() && base + (b.len() as u64) < ctx.snap.len() && !ctx.selected;
    Some(describe(what, &r, base, &data, p.as_ref(), confidence)).filter(|_| !cut)
}

/// Extend a line of base64 over its neighbours: equally long lines with the same few
/// characters in front, as in PEM, MIME and signed scripts (`# MII…`), and a shorter last one.
fn join_lines(b: &[u8], r: &mut Run) {
    let sol = |i: usize| b[..i].iter().rposition(|&c| c == b'\n').map_or(0, |n| n + 1);
    // Contents of the line at `i` without its line break, and the start of the next line.
    let line = |i: usize| {
        let end = b[i..].iter().position(|&c| c == b'\n').map_or(b.len(), |n| i + n);
        (i..end - b[i..end].ends_with(b"\r") as usize, end + 1)
    };
    let first = sol(r.range.start);
    if r.range.start - first > 4 || line(first).0.end != r.range.end {
        return;
    }
    let prefix = b[first..r.range.start].to_vec();
    let body = |i: usize| {
        let (l, next) = line(i);
        let text = b[l.clone()].strip_prefix(&prefix[..])?;
        (!text.is_empty() && text.iter().all(|&c| sextet(c).is_some() || c == b'=')).then_some((l.end - text.len()..l.end, next))
    };
    let mut parts = vec![r.range.clone()];
    // The cursor may be on the short last line, so the one above sets the width.
    let above = |i: usize| i.checked_sub(1).map(sol).and_then(|p| Some((p, body(p)?.0)));
    let width = above(first).map_or(r.range.len(), |a| a.1.len()).max(r.range.len());
    if width < 32 {
        return;
    }
    let mut at = first;
    while let Some((p, l)) = above(at).filter(|a| a.1.len() == width) {
        parts.push(l);
        at = p;
    }
    parts.reverse();
    let mut next = line(first).1;
    while parts[parts.len() - 1].len() == width && next < b.len() {
        let Some((l, n)) = body(next).filter(|l| l.0.len() <= width) else { break };
        parts.push(l);
        next = n;
    }
    r.chars = parts.iter().flat_map(|p| &b[p.clone()]).copied().collect();
    r.range = parts[0].start..parts[parts.len() - 1].end;
}

/// Hex digit pairs, bare or separated as in `41 42`, `0x41, 0x42` and `\x41\x42`.
fn hex_text(ctx: &Ctx, b: &[u8], at: usize, base: u64) -> Option<Insight> {
    let r = run(ctx, b, at, |c| c.is_ascii_hexdigit() || matches!(c, b' ' | b',' | b'x' | b'\\' | b':' | b'-'))?;
    let digits = |s: &[u8]| s.iter().filter(|c| c.is_ascii_hexdigit()).count();
    let bare = r.chars.iter().all(u8::is_ascii_hexdigit);
    let (r, data) = if bare {
        let data = r.chars.chunks_exact(2).map(|p| nibble(p[0]) << 4 | nibble(p[1])).collect::<Vec<u8>>();
        (r, data)
    } else {
        // Bytes between separators must be exactly two digits.
        let step = 1 + r.wide as usize;
        let sep = |c: &u8| !c.is_ascii_hexdigit() && *c != b'x';
        let lead = r.chars.iter().take_while(|c| sep(c) && **c != b'\\').count();
        let tail = r.chars.iter().rev().take_while(|c| sep(c)).count();
        let chars = r.chars.get(lead..r.chars.len() - tail)?.to_vec();
        let range = r.range.start + lead * step..r.range.start + (lead + chars.len()) * step;
        let parts: Vec<&[u8]> = chars.split(sep).filter(|p| !p.is_empty()).collect();
        let prefix = |p: &[u8]| p.starts_with(b"0x") as usize * 2 + p.starts_with(b"x") as usize;
        let n = prefix(parts.first()?);
        if parts.len() < 8 || !parts.iter().all(|p| p.len() == n + 2 && prefix(p) == n && digits(&p[n..]) == 2) || !range.contains(&at) {
            return None;
        }
        let data = parts.iter().map(|p| nibble(p[n]) << 4 | nibble(p[n + 1])).collect();
        (Run { chars, range, wide: r.wide }, data)
    };
    if data.len() < 6 || bare && r.chars.len() % 2 != 0 {
        return None;
    }
    if let Some(p) = payload(&data) {
        return Some(describe("Hex", &r, base, &data, Some(&p), if data.len() < 8 { 0.8 } else { 0.96 }));
    }
    // Digests: exact length, one case, a natural mix of letters and digits.
    let kind = match r.chars.len() {
        32 => "MD5",
        40 => "SHA-1",
        64 => "SHA-256",
        96 => "SHA-384",
        128 => "SHA-512",
        _ => return None,
    };
    let c = &r.chars;
    let letters = c.iter().filter(|c| c.is_ascii_alphabetic()).count();
    let mixed = c.iter().any(u8::is_ascii_uppercase) && c.iter().any(u8::is_ascii_lowercase);
    if !bare || mixed || letters * 6 < c.len() || letters * 5 > c.len() * 3 || distinct(c) < 11 {
        return None;
    }
    let range = base + r.range.start as u64..base + r.range.end as u64;
    // Part of a longer run, or the tail of a generated name such as `lambda_157a…`.
    let joined = |p: Option<u64>| p.and_then(|p| ctx.snap.byte(p)).is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_');
    if joined(range.start.checked_sub(1)) || joined(Some(range.end)) {
        return None;
    }
    let detail = format!("{} hex digits, {} bytes of evenly spread values", c.len(), data.len());
    Some(insight("hex-digest", format!("{kind}-sized hex digest"), detail, range, 0.7, Some(("Copy digest", Suggestion::Copy(String::from_utf8_lossy(c).into())))))
}

fn nibble(c: u8) -> u8 {
    (c as char).to_digit(16).unwrap_or(0) as u8
}

pub fn unascii85(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut group = vec![];
    for &c in s.iter().filter(|c| !c.is_ascii_whitespace()) {
        match c {
            b'z' if group.is_empty() => out.extend([0; 4]),
            b'!'..=b'u' => group.push(c - b'!'),
            _ => return None,
        }
        if group.len() == 5 {
            let v = group.iter().try_fold(0u32, |a, &d| a.checked_mul(85)?.checked_add(d as u32))?;
            out.extend(v.to_be_bytes());
            group.clear();
        }
    }
    if group.len() > 1 {
        let keep = group.len() - 1;
        group.resize(5, 84);
        let v = group.iter().try_fold(0u32, |a, &d| a.checked_mul(85)?.checked_add(d as u32))?;
        out.extend(&v.to_be_bytes()[..keep]);
    }
    Some(out)
}

/// ASCII85 has no structure of its own, so it must decode to something recognised.
fn ascii85(b: &[u8], at: usize, base: u64) -> Option<Insight> {
    const NEAR: usize = 4096;
    let ok = |c: &u8| matches!(c, b'!'..=b'u' | b'z' | b'\r' | b'\n');
    if !ok(&b[at]) {
        return None;
    }
    // The `<~` and `~>` markers end the run by themselves, since `~` is not a digit.
    let lo = at.saturating_sub(NEAR);
    let start = b[lo..at].iter().rposition(|c| !ok(c)).map_or(lo, |i| lo + i + 1);
    let end = b[at..b.len().min(at + NEAR)].iter().position(|c| !ok(c)).map_or(b.len().min(at + NEAR), |i| at + i);
    let s = &b[start..end];
    if s.len() < 15 || text::bits(&s[..s.len().min(512)]) < 6.0 {
        return None;
    }
    let data = unascii85(s)?;
    let p = payload(&data)?;
    let r = Run { chars: s.to_vec(), range: start..end, wide: false };
    Some(describe("ASCII85", &r, base, &data, Some(&p), 0.95))
}
