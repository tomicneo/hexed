//! Pattern parsing and parallel search over a snapshot.
use super::{buffer::Snapshot, edge::Edge, jobs::Token, narrow::form};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{
    ops::Range,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

pub const MATCH_LIMIT: usize = 1_000_000;
const CHUNK: u64 = 256 << 10;
/// How far past a chunk to read for the rest of a regex match. Longer ones take a second look.
const REGEX_OVERLAP: u64 = if cfg!(test) { 8 } else { 4096 };
/// A regex search ends early at an attempt that is still going after this many bytes. An edited
/// document has to be copied together to search it, and that has to fit in memory.
const REGEX_MAX: u64 = 1 << 30;
/// Hits in a 4 KB sample up to which a byte is rare enough to look for with `memchr` alone.
const MEMCHR_MAX: u32 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Hex,
    Text,
    Utf16,
    Regex,
    Value,
}

impl Mode {
    pub const ALL: [Mode; 5] = [Mode::Hex, Mode::Text, Mode::Utf16, Mode::Regex, Mode::Value];
    pub fn label(self) -> &'static str {
        ["Hex", "Text", "UTF-16", "Regex", "Value"][self as usize]
    }
    pub fn hint(self) -> &'static str {
        [
            "48 8B ?? 0?",
            "text to find",
            "wide string to find",
            r"\x4D\x5A.{58}",
            "0x140001000 or 1337",
        ][self as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Masked {
    pub value: u8,
    pub mask: u8,
}

#[derive(Clone)]
pub enum Pattern {
    Bytes(Vec<Masked>),
    Regex(regex::bytes::Regex),
    Number(Number),
}

/// Bytes searched for a number at a time.
const BLOCK: usize = 16 << 10;

/// A number in every form a program may keep it in: an integer, a float or a double.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Number {
    /// With 4 or 8 bytes. What fits into 2 is looked for in that size as well.
    whole: Option<(u64, u8)>,
    /// What shows as the number typed when it is rounded to as many digits, from and to.
    real: Option<(f64, f64, f64)>,
}

impl Number {
    pub fn parse(s: &str) -> Result<Self, String> {
        const HELP: &str = "Write a number, such as 100, -2.5 or 0x64";
        let s = s.trim().replace('_', "");
        let (neg, body) = s.strip_prefix('-').map_or((false, &*s), |b| (true, b));
        let hex = body.strip_prefix("0x").or(body.strip_prefix("0X"));
        let whole = hex.map_or_else(|| body.parse::<u64>().ok(), |h| u64::from_str_radix(h, 16).ok()).filter(|v| !neg || *v <= 1 << 63);
        let whole = whole.map(|v| if neg { v.wrapping_neg() } else { v });
        let form = |v: u64| match v as i64 {
            i if i32::try_from(i).is_ok() => (v as u32 as u64, form::INT),
            _ if !neg && v <= u32::MAX as u64 => (v, form::UNSIGNED),
            _ => (v, form::LONG),
        };
        let digit = body.starts_with(|c: char| c.is_ascii_digit() || c == '.');
        let real = if hex.is_none() && digit { s.parse::<f64>().ok().filter(|v| v.is_finite()) } else { None };
        if real == Some(0.0) || whole == Some(0) {
            // All zeros in every form.
            return Ok(Self { whole: Some((0, form::INT)), real: None });
        }
        let real = real.map(|v| {
            let digits = body.split_once('.').map_or(0, |d| d.1.len() as i32);
            let half = if body.contains(['e', 'E']) { v.abs() * 1e-6 } else { 0.5 * 10f64.powi(-digits) };
            (v, v - half, v + half)
        });
        if whole.is_none() && real.is_none() {
            return Err(HELP.into());
        }
        Ok(Self { whole: whole.map(form), real })
    }

    /// The same as an integer alone. `None` for hex digits, which say how wide the number is.
    pub fn integer(s: &str) -> Option<Self> {
        let n = Self::parse(s).ok().filter(|n| n.whole.is_some() && !s.contains(['x', 'X']))?;
        Some(Self { real: None, ..n })
    }

    pub fn is_zero(&self) -> bool {
        self.whole.is_some_and(|w| w.0 == 0)
    }

    /// In 2 bytes, and in which form.
    fn short(&self) -> Option<(u16, u8)> {
        let (v, form) = self.whole.filter(|w| w.0 != 0)?;
        let short = if v as i32 <= i16::MAX as i32 { form::SHORT } else { form::WORD };
        (form == form::INT && (-0x8000..=0xFFFF).contains(&(v as i32))).then_some((v as u16, short))
    }

    /// Where it is and in which form, in order, until `hit` has enough. Only every `each`th byte is
    /// looked at, 1 or 4.
    pub fn find(&self, hay: &[u8], each: usize, mut hit: impl FnMut(usize, u8) -> bool) {
        // All forms are found by one half: a range of 32-bit words, and how far before it they begin.
        let mut tests: Vec<(u32, u32, u8)> = vec![];
        if let Some((v, form)) = self.whole {
            tests.push((v as u32, 0, form));
        }
        if let Some((v, from, to)) = self.real {
            let mut range = |a: u32, b: u32, form| tests.push((a.min(b), a.max(b) - a.min(b), form));
            if (v as f32).is_finite() && v as f32 != 0.0 {
                range((from as f32).to_bits(), (to as f32).to_bits(), form::FLOAT);
            }
            range((from.to_bits() >> 32) as u32, (to.to_bits() >> 32) as u32, form::DOUBLE);
        }
        let sure = |at: usize, form: u8| -> Option<usize> {
            let long = |at: usize| Some(u64::from_le_bytes(hay.get(at..at + 8)?.try_into().unwrap()));
            let (v, from, to) = self.real.unwrap_or_default();
            match form {
                form::LONG => (long(at)? == self.whole?.0).then_some(at),
                form::FLOAT => {
                    let f = f32::from_le_bytes(hay[at..at + 4].try_into().unwrap());
                    ((from..to).contains(&(f as f64)) || f == v as f32).then_some(at)
                }
                form::DOUBLE => {
                    let at = at.checked_sub(4)?;
                    (from..to).contains(&f64::from_bits(long(at)?)).then_some(at)
                }
                _ => Some(at),
            }
        };
        let Some(&first) = tests.first() else { return };
        let all: [(u32, u32, u8); 3] = std::array::from_fn(|i| *tests.get(i).unwrap_or(&first));
        let short = self.short().map(|(v, form)| (exact(v.to_le_bytes()), form));
        let mut found: Vec<(usize, u8)> = vec![];
        // Block by block, so that a number that is everywhere fills no memory.
        for start in (0..hay.len()).step_by(BLOCK) {
            let end = (start + BLOCK).min(hay.len());
            for shift in (start..start + 4).step_by(each) {
                let words = hay.get(shift..(end + shift - start).min(hay.len())).unwrap_or_default().as_chunks::<4>().0;
                for (n, block) in words.chunks(16).enumerate() {
                    let hits = |w: &[u8; 4]| all.iter().fold(false, |any, t| any | (u32::from_le_bytes(*w).wrapping_sub(t.0) <= t.1));
                    if !block.iter().fold(false, |any, w| any | hits(w)) {
                        continue;
                    }
                    for (i, w) in block.iter().enumerate() {
                        let w = u32::from_le_bytes(*w);
                        let at = shift + (n * 16 + i) * 4;
                        found.extend(tests.iter().filter(|t| w.wrapping_sub(t.0) <= t.1).filter_map(|t| Some((sure(at, t.2)?, t.2))));
                    }
                }
            }
            if let Some((p, form)) = &short {
                find_overlapping(p, &hay[start..(end + 1).min(hay.len())], |i, _| {
                    found.push((start + i, *form));
                    true
                });
            }
            found.sort_unstable();
            // An integer begins with its lower half.
            found.dedup_by(|b, a| form::size(b.1) == Some(2) && a.0 == b.0);
            // The next block can find a double that begins 4 bytes before it.
            let ready = if end == hay.len() { found.len() } else { found.partition_point(|f| f.0 + 4 < end) };
            if !found.drain(..ready).all(|(at, form)| hit(at, form)) {
                return;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Match {
    pub start: u64,
    pub len: u64,
}

impl Match {
    pub fn end(&self) -> u64 {
        self.start + self.len
    }
}

fn exact(bytes: impl IntoIterator<Item = u8>) -> Vec<Masked> {
    bytes.into_iter().map(|value| Masked { value, mask: 0xFF }).collect()
}

/// Parse `48 8B ?? 0? C3`. Spacing is optional; a lone `?` is a whole wildcard byte.
pub fn parse_hex_pattern(s: &str) -> Result<Vec<Masked>, String> {
    let mut out = Vec::new();
    for word in s.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()) {
        let w = word.trim_start_matches("0x").trim_start_matches("\\x");
        if w == "?" || w == "*" {
            out.push(Masked { value: 0, mask: 0 });
            continue;
        }
        let nib: Vec<char> = w.chars().collect();
        if nib.len() % 2 != 0 {
            return Err(format!("'{w}' has an odd number of digits"));
        }
        for pair in nib.chunks(2) {
            let mut m = Masked { value: 0, mask: 0 };
            for &c in pair {
                m.value <<= 4;
                m.mask <<= 4;
                if c != '?' && c != '*' {
                    m.value |= c.to_digit(16).ok_or_else(|| format!("'{c}' is not a hex digit"))? as u8;
                    m.mask |= 0xF;
                }
            }
            out.push(m);
        }
    }
    if out.iter().all(|m| m.mask == 0) && !out.is_empty() {
        return Err("needs at least one fixed byte".into());
    }
    Ok(out)
}

/// Make ASCII letters match in either case. `width` is the size of a character: the bytes of a
/// wide one may look like letters without being any.
fn fold_case(p: &mut [Masked], width: usize) {
    for c in p.chunks_exact_mut(width) {
        if c[0].value.is_ascii_alphabetic() && c[1..].iter().all(|m| m.value == 0) {
            c[0] = Masked { value: c[0].value & 0xDF, mask: 0xDF };
        }
    }
}

fn parse_value(s: &str) -> Result<Vec<u8>, String> {
    let s = s.trim().replace('_', "");
    let (neg, body) = s.strip_prefix('-').map_or((false, &*s), |b| (true, b));
    // Hex digits also say how wide the value is, at least.
    let (v, mut width) = if let Some(h) = body.strip_prefix("0x").or(body.strip_prefix("0X")) {
        (u64::from_str_radix(h, 16).map_err(|_| "not a 64-bit number")?, h.len().div_ceil(2).next_power_of_two().min(8))
    } else {
        (body.parse().map_err(|_| "not a 64-bit number")?, 2)
    };
    if neg && v > 1 << 63 {
        return Err("not a 64-bit number".into());
    }
    // The sign takes a bit as well.
    let need = if neg { v.saturating_mul(2).saturating_sub(1) } else { v };
    while width < 8 && need >> (width * 8) != 0 {
        width *= 2;
    }
    let v = if neg { v.wrapping_neg() } else { v };
    Ok(v.to_le_bytes()[..width].to_vec())
}

impl Pattern {
    /// `loose` lets text match in either case, and a value in any form a number can have.
    pub fn parse(mode: Mode, s: &str, loose: bool) -> Result<Pattern, String> {
        if s.is_empty() {
            return Err(String::new());
        }
        let mut bytes = match mode {
            Mode::Hex => return parse_hex_pattern(s).and_then(|p| if p.is_empty() { Err(String::new()) } else { Ok(Pattern::Bytes(p)) }),
            Mode::Value if loose => return Number::parse(s).map(Pattern::Number),
            Mode::Value => return parse_value(s).map(|v| Pattern::Bytes(exact(v))),
            Mode::Regex => {
                // As flags in the pattern, so that its text alone says what it means.
                return regex::bytes::Regex::new(&format!("(?s{}-u){s}", if loose { "i" } else { "" }))
                    .map(Pattern::Regex)
                    .map_err(|e| e.to_string().lines().last().unwrap_or("invalid regex").trim().to_string());
            }
            Mode::Text => exact(s.bytes()),
            Mode::Utf16 => exact(s.encode_utf16().flat_map(u16::to_le_bytes)),
        };
        if loose {
            fold_case(&mut bytes, if mode == Mode::Utf16 { 2 } else { 1 });
        }
        Ok(Pattern::Bytes(bytes))
    }

    fn overlap(&self) -> u64 {
        match self {
            Pattern::Bytes(p) => p.len().saturating_sub(1) as u64,
            Pattern::Regex(_) => REGEX_OVERLAP,
            Pattern::Number(_) => 7,
        }
    }

    /// Non-overlapping matches in `hay` as `(start, len)`.
    pub fn find_in(&self, hay: &[u8], hit: impl FnMut(usize, usize) -> bool) {
        self.find_from(hay, 0, hit)
    }

    /// Matches starting at or after `at`. A regex can look back past it, for `^` and `\b`.
    fn find_from(&self, hay: &[u8], mut at: usize, mut hit: impl FnMut(usize, usize) -> bool) {
        match self {
            Pattern::Bytes(p) => find_bytes(p, &hay[at..], p.len(), |i, n| hit(at + i, n)),
            Pattern::Number(n) => {
                let (from, mut on) = (at, true);
                n.find(&hay[from..], 1, |i, form| {
                    if on && from + i >= at {
                        let len = form::size(form).unwrap_or(0) as usize;
                        at = from + i + len;
                        on = hit(from + i, len);
                    }
                    on
                });
            }
            Pattern::Regex(re) => {
                while at <= hay.len()
                    && let Some(m) = re.find_at(hay, at)
                {
                    if !m.is_empty() && !hit(m.start(), m.len()) {
                        return;
                    }
                    at = m.end() + m.is_empty() as usize;
                }
            }
        }
    }

    /// Matches that start inside `range`, judged as if the search began there. Returns up to where
    /// that is certain: an attempt starting there runs on past what was read, unless it is the end
    /// of `range`.
    fn find_within(&self, snap: &Snapshot, edge: Option<&Edge>, range: Range<u64>, mut hit: impl FnMut(Match) -> bool) -> u64 {
        let lead = range.start.min(1);
        let base = range.start - lead;
        let to = range.end + self.overlap();
        let hay = snap.slice(base..to);
        let mut hit = |i: usize, n: usize| {
            let m = Match { start: base + i as u64, len: n as u64 };
            m.start < range.end && hit(m)
        };
        if let (Pattern::Regex(re), Some(edge)) = (self, edge)
            && to < snap.len()
        {
            return base + edge.find(re, &hay, lead as usize, (range.end - base) as usize, hit) as u64;
        }
        self.find_from(&hay, lead as usize, &mut hit);
        range.end
    }
}

/// One bit per byte that is 1. The others must be 0.
pub(crate) fn bits(flags: &[u8; 64]) -> u64 {
    let mut out = 0;
    for (i, c) in flags.chunks_exact(8).enumerate() {
        // The multiplication gathers the low bit of all eight bytes in the top byte.
        out |= (u64::from_le_bytes(c.try_into().unwrap()).wrapping_mul(0x0102_0408_1020_4080) >> 56) << (i * 8);
    }
    out
}

/// Every place where `p` occurs, even where that overlaps the one before.
pub(crate) fn find_overlapping(p: &[Masked], hay: &[u8], hit: impl FnMut(usize, usize) -> bool) {
    find_bytes(p, hay, 1, hit)
}

/// Occurrences of `p`, each at least `apart` bytes after the one before.
fn find_bytes(p: &[Masked], hay: &[u8], apart: usize, mut hit: impl FnMut(usize, usize) -> bool) {
    if p.is_empty() || hay.len() < p.len() {
        return;
    }
    // Look for the two positions that match the least of this data, judged by a sample.
    let mut seen = [0u32; 256];
    let step = (hay.len() / 64).max(64);
    hay.chunks(step).flat_map(|c| &c[..c.len().min(64)]).for_each(|&b| seen[b as usize] += 1);
    let count = |m: &Masked| (0..=255u8).filter(|b| (b ^ m.value) & m.mask == 0).map(|b| seen[b as usize]).sum::<u32>();
    let mut rank: Vec<_> = p.iter().enumerate().map(|(i, m)| (count(m), m.mask == 0, i)).collect();
    rank.sort_unstable();
    let (rarest, _, a) = rank[0];
    let b = rank.get(1).map_or(a, |r| r.2);

    let matches_at = |i: usize| p.iter().zip(&hay[i..]).all(|(m, &b)| (b ^ m.value) & m.mask == 0);
    let last = hay.len() - p.len();
    let mut i = 0;
    if p[a].mask == 0xFF && rarest <= MEMCHR_MAX {
        for at in memchr::memchr_iter(p[a].value, &hay[a..=last + a]) {
            if at >= i && matches_at(at) {
                if !hit(at, p.len()) {
                    return;
                }
                i = at + apart;
            }
        }
        return;
    }
    let (ma, mb) = (p[a], p[b]);
    'blocks: while i + 63 <= last {
        let x: &[u8; 64] = hay[i + a..][..64].try_into().unwrap();
        let y: &[u8; 64] = hay[i + b..][..64].try_into().unwrap();
        let flags = std::array::from_fn(|j| ((x[j] ^ ma.value) & ma.mask | (y[j] ^ mb.value) & mb.mask == 0) as u8);
        let mut found = bits(&flags);
        while found != 0 {
            let j = found.trailing_zeros() as usize;
            if !matches_at(i + j) {
                found &= found - 1;
                continue;
            }
            if !hit(i + j, p.len()) {
                return;
            }
            let next = j + apart;
            if next >= 64 {
                i += next;
                continue 'blocks;
            }
            found &= !0 << next;
        }
        i += 64;
    }
    while i <= last {
        if !matches_at(i) {
            i += 1;
        } else if hit(i, p.len()) {
            i += apart;
        } else {
            return;
        }
    }
}

/// Run `work` on the start of every chunk in parallel and return the results in order.
///
/// Chunks are claimed in document order, so what has run once `enough` turns true (or the
/// job is cancelled) is a prefix of the file without gaps.
pub(crate) fn chunked<T: Send>(range: Range<u64>, chunk: u64, token: &Token, enough: impl Fn() -> bool + Sync, work: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let mut parts: Vec<(u64, T)> = range
        .step_by(chunk as usize)
        .take_while(|_| !token.cancelled() && !enough())
        .par_bridge()
        .map(|base| {
            let out = work(base);
            token.advance(chunk);
            (base, out)
        })
        .collect();
    parts.sort_unstable_by_key(|p| p.0);
    parts.into_iter().map(|p| p.1).collect()
}

/// All matches in document order, capped at [`MATCH_LIMIT`].
pub fn find_all(snap: &Snapshot, pat: &Pattern, token: &Token) -> Vec<Match> {
    find_chunked(snap, pat, CHUNK, MATCH_LIMIT, token)
}

/// The first match at or after `from`. Reads little more of the file than it has to.
pub fn find_next(snap: &Snapshot, pat: &Pattern, from: u64, token: &Token) -> Option<Match> {
    find_after(snap, pat, from, CHUNK, 1, token).pop()
}

fn find_chunked(snap: &Snapshot, pat: &Pattern, chunk: u64, limit: usize, token: &Token) -> Vec<Match> {
    find_after(snap, pat, 0, chunk, limit, token)
}

/// The first `limit` matches of a search that begins at `from`.
fn find_after(snap: &Snapshot, pat: &Pattern, from: u64, chunk: u64, limit: usize, token: &Token) -> Vec<Match> {
    let len = snap.len();
    token.set_total(len.saturating_sub(from));
    let edge = match pat {
        Pattern::Regex(re) => Edge::new(re, REGEX_OVERLAP as usize),
        _ => None,
    };
    let edge = edge.as_ref();
    let mut all: Vec<Match> = vec![];
    // All matches that start before this are in `all`, and none reaches past it.
    let mut done = from;
    // Joining chunks can leave fewer matches than were counted, so there may be another round.
    while done < len && all.len() < limit && !token.cancelled() {
        let need = limit - all.len();
        let found = AtomicUsize::new(0);
        let parts = chunked(done..len, chunk, token, || found.load(Relaxed) >= need, |base| {
            let mut out: Vec<Match> = vec![];
            let sure = pat.find_within(snap, edge, base..(base + chunk).min(len), |m| {
                out.push(m);
                out.len() < need
            });
            found.fetch_add(out.len(), Relaxed);
            (base, if out.len() == need { out[need - 1].end() } else { sure }, out)
        });
        all.reserve(parts.iter().map(|p| p.2.len()).sum::<usize>().min(need));
        for (base, mut sure, part) in parts {
            let end = (base + chunk).min(len);
            if done >= end {
                continue;
            }
            let mut rest = &part[..];
            if done > base && (sure < done || part.first().is_some_and(|m| m.start < done)) {
                // A match reaches into this chunk, so the ones after it may line up differently.
                // Search again from its end until both agree.
                rest = &[];
                let mut k = 0;
                let again = pat.find_within(snap, edge, done..end, |m| {
                    k += part[k..].iter().take_while(|o| o.start < m.start).count();
                    if part.get(k) == Some(&m) {
                        rest = &part[k..];
                        return false;
                    }
                    all.push(m);
                    all.len() < limit
                });
                if rest.is_empty() {
                    sure = again;
                }
            }
            all.extend_from_slice(&rest[..rest.len().min(limit - all.len())]);
            done = sure.max(all.last().map_or(0, Match::end));

            // Something that starts here is too long for the overlap: look at more and more.
            let mut size = 2 * (end + pat.overlap()).saturating_sub(done);
            while done < end && all.len() < limit {
                if size > REGEX_MAX || token.cancelled() {
                    return all;
                }
                let sure = pat.find_within(snap, edge, done..(done + size).min(len), |m| {
                    all.push(m);
                    all.len() < limit && !token.cancelled()
                });
                let next = sure.max(all.last().map_or(0, Match::end));
                if next - done < size / 2 {
                    size *= 2;
                }
                done = next;
            }
            if all.len() >= limit {
                return all;
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::buffer::Buffer;

    fn run(hay: &[u8], mode: Mode, q: &str, ic: bool) -> Vec<u64> {
        let p = Pattern::parse(mode, q, ic).unwrap();
        find_all(&Snapshot::from_vec(hay.to_vec()), &p, &Token::default()).iter().map(|m| m.start).collect()
    }

    #[test]
    fn hex_wildcards() {
        let hay = [0x48, 0x8B, 0x05, 0x11, 0x48, 0x8B, 0x0D, 0x22, 0x48];
        assert_eq!(run(&hay, Mode::Hex, "48 8B ?? 11", false), [0]);
        assert_eq!(run(&hay, Mode::Hex, "488B0?", false), [0, 4]);
        assert_eq!(run(&hay, Mode::Hex, "? 48", false), [3, 7]);
        assert!(parse_hex_pattern("4").is_err());
        assert!(parse_hex_pattern("ZZ").is_err());
        assert!(parse_hex_pattern("??").is_err());
    }

    #[test]
    fn text_modes() {
        assert_eq!(run(b"Kernel32 kernel32", Mode::Text, "kernel", false), [9]);
        assert_eq!(run(b"Kernel32 kernel32", Mode::Text, "kernel", true), [0, 9]);
        assert_eq!(run(b"xh\0i\0", Mode::Utf16, "hi", false), [1]);
        assert_eq!(run(b"ab12cd345", Mode::Regex, r"\d+", false), [2, 6]);
        assert_eq!(run(b"\xff\xfeA", Mode::Regex, r"\xff.A", false), [0]);
    }

    #[test]
    fn only_letters_ignore_case_in_wide_text() {
        let wide = |s: &str| -> Vec<u8> { s.encode_utf16().flat_map(u16::to_le_bytes).collect() };
        assert_eq!(run(&wide("xKeRnel"), Mode::Utf16, "kernel", true), [2]);
        // Both bytes of this look like letters.
        assert_eq!(run(&wide("\u{4140}\u{6140}\u{6160}"), Mode::Utf16, "\u{6140}", true), [2]);
        assert_eq!(run(&wide("\u{4100}\u{6100}"), Mode::Utf16, "\u{6100}", true), [2]);
    }

    #[test]
    fn values() {
        assert_eq!(parse_value("0x1234").unwrap(), [0x34, 0x12]);
        assert_eq!(parse_value("0x00001234").unwrap(), [0x34, 0x12, 0, 0]);
        assert_eq!(parse_value("1337").unwrap(), [0x39, 5]);
        assert_eq!(parse_value("-1").unwrap(), [0xFF, 0xFF]);
        assert_eq!(parse_value("0x140001000").unwrap().len(), 8);
        assert_eq!(parse_value("-0x80").unwrap(), [0x80]);
        assert_eq!(parse_value("-0xFF").unwrap(), [0x01, 0xFF], "the sign needs a second byte");
        assert_eq!(parse_value("-0x80000001").unwrap(), [0xFF, 0xFF, 0xFF, 0x7F, 0xFF, 0xFF, 0xFF, 0xFF]);
        assert_eq!(parse_value("-0x8000000000000000").unwrap(), i64::MIN.to_le_bytes());
        assert!(parse_value("-0xFFFFFFFFFFFFFFFF").is_err() && parse_value("-9223372036854775809").is_err());
        assert!(parse_value("nope").is_err());
    }

    #[test]
    fn finds_across_chunk_boundary_once() {
        let mut hay = vec![0u8; CHUNK as usize * 2 + 100];
        let at = CHUNK as usize - 2;
        hay[at..at + 4].copy_from_slice(b"EDGE");
        hay[CHUNK as usize + 50] = b'E';
        assert_eq!(run(&hay, Mode::Text, "EDGE", false), [at as u64]);
        assert_eq!(run(&hay, Mode::Regex, "ED+GE", false), [at as u64]);
    }

    #[test]
    fn matches_do_not_overlap() {
        assert_eq!(run(&[0; 10], Mode::Hex, "00 00 00", false), [0, 3, 6]);
    }

    #[test]
    fn a_number_is_found_in_any_form() {
        let mut hay = vec![0xEE; 3000];
        let mut put = |at: usize, b: &[u8]| hay[at..at + b.len()].copy_from_slice(b);
        put(5, &250i32.to_le_bytes());
        // Across the border of two chunks.
        put(1021, &250f64.to_le_bytes());
        put(2046, &250f32.to_le_bytes());
        put(2500, &249.4f32.to_le_bytes());
        put(2600, &(-250i32).to_le_bytes());
        put(2700, &0xFFFF_FFFFu32.to_le_bytes());
        put(2800, &0x1_0000_0000u64.to_le_bytes());
        put(2900, &2.5f32.to_le_bytes());
        put(2950, &500i16.to_le_bytes());
        let snap = Buffer::from_vec(hay).snapshot();
        let find = |q: &str| -> Vec<(u64, u64)> {
            let p = Pattern::parse(Mode::Value, q, true).unwrap();
            find_chunked(&snap, &p, 1024, 1000, &Token::default()).iter().map(|m| (m.start, m.len)).collect()
        };
        assert_eq!(find("250"), [(5, 4), (1021, 8), (2046, 4)]);
        assert_eq!(find("0xFA"), [(5, 4)]);
        assert_eq!(find("249.4"), [(2500, 4)]);
        assert_eq!(find("-250"), [(2600, 4)]);
        assert_eq!(find("4294967295"), [(2700, 4)]);
        assert_eq!(find("4294967296"), [(2800, 8)]);
        assert_eq!(find("2.50"), [(2900, 4)]);
        assert_eq!(find("500"), [(2950, 2)]);
        for bad in ["x", "1.2.3", "", "-", "0xZZ", "inf", "nan"] {
            assert!(Pattern::parse(Mode::Value, bad, true).is_err(), "{bad}");
        }
    }

    /// Everything at the border of two blocks, in order, and no more than was asked for.
    #[test]
    fn numbers_come_in_order_and_stop() {
        let mut hay = vec![0xEE; 3 * BLOCK];
        let put = [(BLOCK - 9, form::SHORT), (BLOCK - 4, form::DOUBLE), (BLOCK + 5, form::INT), (2 * BLOCK - 1, form::SHORT), (2 * BLOCK + 3, form::FLOAT), (3 * BLOCK - 2, form::SHORT)];
        for (at, f) in put {
            let b = match f {
                form::SHORT => 100i16.to_le_bytes().to_vec(),
                form::INT => 100i32.to_le_bytes().to_vec(),
                form::FLOAT => 100f32.to_le_bytes().to_vec(),
                _ => 100f64.to_le_bytes().to_vec(),
            };
            hay[at..at + b.len()].copy_from_slice(&b);
        }
        let n = Number::parse("100").unwrap();
        for most in [1, 3, 100] {
            let mut out = vec![];
            n.find(&hay, 1, |at, form| {
                out.push((at, form));
                out.len() < most
            });
            assert_eq!(out, put[..most.min(put.len())]);
        }
        let whole = |s: &str| Number::integer(s).map(|n| n.real);
        assert_eq!([whole("100"), whole("0x64"), whole("1.5"), whole("x")], [Some(None), None, None, None]);
    }

    /// What `find_all` must return, one position at a time.
    fn naive(hay: &[u8], pat: &Pattern, limit: usize) -> Vec<Match> {
        let mut out = Vec::new();
        match pat {
            Pattern::Regex(re) => out.extend(re.find_iter(hay).filter(|m| !m.is_empty()).map(|m| Match { start: m.start() as u64, len: m.len() as u64 })),
            Pattern::Bytes(p) => {
                let mut i = 0;
                while i + p.len() <= hay.len() {
                    let hit = p.iter().zip(&hay[i..]).all(|(m, b)| b & m.mask == m.value & m.mask);
                    if hit {
                        out.push(Match { start: i as u64, len: p.len() as u64 });
                    }
                    i += if hit { p.len() } else { 1 };
                }
            }
            Pattern::Number(_) => unreachable!("numbers have a test of their own"),
        }
        out.truncate(limit);
        out
    }

    #[test]
    fn agrees_with_a_naive_search() {
        let mut seed = 0x9E3779B97F4A7C15u64;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n
        };
        for round in 0..4000 {
            // From all bytes equal to fully random; small alphabets give many overlapping candidates.
            let alphabet = [1, 2, 3, 256][round % 4];
            let len = rnd(700);
            let hay: Vec<u8> = (0..len).map(|_| (rnd(alphabet) as u8).wrapping_mul(0x21)).collect();
            let n = [1, 2, 3, 8, 70, 130][rnd(6)];
            // Taken from the data, so that it occurs, sometimes at the very end.
            let at = if rnd(4) == 0 { len.saturating_sub(n) } else { rnd(len + 1) };
            let mut p = exact(hay[at..].iter().copied().chain(std::iter::repeat(0)).take(n));
            for m in &mut p {
                m.mask = [0xFF, 0xFF, 0xFF, 0xF0, 0x0F, 0xDF, 0][rnd(if round % 3 == 0 { 1 } else { 7 })];
            }
            let snap = Snapshot::from_vec(hay.clone());
            let pat = Pattern::Bytes(p.clone());
            let want = naive(&hay, &pat, usize::MAX);
            for (chunk, limit) in [(1 << 20, usize::MAX), (1 + rnd(200) as u64, usize::MAX), (64, 1 + rnd(20))] {
                let got = find_chunked(&snap, &pat, chunk, limit, &Token::default());
                assert_eq!(got, want[..want.len().min(limit)], "round {round}, chunk {chunk}, limit {limit}, pattern {p:?}");
            }
            let from = rnd(len + 1);
            let next = naive(&hay[from..], &pat, 1).first().map(|m| m.start + from as u64);
            assert_eq!(find_next(&snap, &pat, from as u64, &Token::default()).map(|m| m.start), next);
        }
    }

    #[test]
    fn regex_ignores_where_chunks_begin() {
        let hay = b"ab aab  abba b aaaab ab".repeat(20);
        let snap = Snapshot::from_vec(hay.clone());
        for q in ["a+b", "^a", r"\ba", r"a\b", "[ab]{2,5}", "b*", "b|a*"] {
            let pat = Pattern::parse(Mode::Regex, q, false).unwrap();
            for chunk in 1..60 {
                assert_eq!(find_chunked(&snap, &pat, chunk, usize::MAX, &Token::default()), naive(&hay, &pat, usize::MAX), "{q}, chunk {chunk}");
            }
        }
    }

    #[test]
    fn long_regex_matches_are_found_whole_or_not_at_all() {
        // Far longer than what is read past a chunk.
        let mut hay = vec![b'a'; 3 * CHUNK as usize];
        *hay.first_mut().unwrap() = b'x';
        *hay.last_mut().unwrap() = b'z';
        let len = hay.len() as u64;
        let snap = Snapshot::from_vec(hay);
        let find = |q: &str| find_all(&snap, &Pattern::parse(Mode::Regex, q, false).unwrap(), &Token::default());
        assert_eq!(find("xa*$"), []);
        assert_eq!(find("xa*"), [Match { start: 0, len: len - 1 }]);
        assert_eq!(find("xa*z"), [Match { start: 0, len }]);
        assert_eq!(find("x.*?z|a{5}$"), [Match { start: 0, len }]);
        assert_eq!(find("a+z$"), [Match { start: 1, len: len - 1 }]);
    }

    /// With all kinds of attempts that run on past a chunk: greedy, lazy, failing, nested in others.
    #[test]
    fn regex_agrees_with_a_naive_search() {
        let mut seed = 0x2545F4914F6CDD1Du64;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n
        };
        let queries = [
            "xa*z", "xa*$", "x.*?y", "x.*y", "x.*y|a", "x[^y]*y|b+", "a+", "a*?b", r"\ba+\b", r"(a|b)+x", "(ab)+", "(ab|ba)*?x", "a{3,}", "a{2,20}x", "(?m)^a.*?$", "^a+", "abxyabxyabxy|b[^y]+",
            "x(a+|b+)*z", "(xa?){9,}|.y", r"a+\B", "b*", "(x|a.*?z)y", "a??b*?x", "(?i)X.{10}A", r"\b.*?\b", "abcd|b.|d.",
        ];
        let queries = queries.map(|q| (q, Pattern::parse(Mode::Regex, q, false).unwrap()));
        for round in 0..100 {
            let letters = &b"abababxyz \n"[..[2, 4, 7, 9, 11][round % 5]];
            let len = 1 + rnd(600);
            let mut hay: Vec<u8> = (0..len).map(|_| letters[rnd(letters.len())]).collect();
            for _ in 0..rnd(4) {
                let at = rnd(len);
                let to = (at + rnd(200)).min(len);
                hay[at..to].fill(letters[rnd(letters.len())]);
            }
            let snap = Snapshot::from_vec(hay.clone());
            for (q, pat) in &queries {
                let want = naive(&hay, pat, usize::MAX);
                for (chunk, limit) in [(1 + rnd(20) as u64, usize::MAX), (1 + rnd(200) as u64, 1 + rnd(30))] {
                    let got = find_chunked(&snap, pat, chunk, limit, &Token::default());
                    assert_eq!(got, want[..want.len().min(limit)], "{q}, chunk {chunk}, limit {limit}, {:?}", String::from_utf8_lossy(&hay));
                }
            }
        }
    }

    /// Chunks count more matches than are left once they are joined.
    #[test]
    fn the_limit_counts_joined_matches() {
        let mut hay: Vec<u8> = (0..4000).map(|i| b"abcd"[(i + 1) % 4]).collect();
        hay[..3].fill(b'x');
        let pat = Pattern::parse(Mode::Regex, "abcd|b.|d.", false).unwrap();
        for limit in [100, 700, 900] {
            assert_eq!(find_chunked(&Snapshot::from_vec(hay.clone()), &pat, 64, limit, &Token::default()), naive(&hay, &pat, limit));
        }
    }

    #[test]
    fn edited_documents_search_like_flat_ones() {
        let mut b = Buffer::from_vec(b"one two three ".repeat(200));
        for i in 0..150 {
            b.replace(i * 17, i % 4, &b"two t"[..i as usize % 6], false);
        }
        let flat = b.view().all().into_owned();
        for (mode, q) in [(Mode::Text, "two"), (Mode::Hex, "74 ?? 6F 2?"), (Mode::Regex, "t[a-z]+ ?t")] {
            let pat = Pattern::parse(mode, q, false).unwrap();
            let want = naive(&flat, &pat, usize::MAX);
            assert!(want.len() > 20);
            assert_eq!(find_chunked(b.view(), &pat, 100, usize::MAX, &Token::default()), want, "{q}");
        }
    }

    #[test]
    fn limit_keeps_the_first_matches() {
        let pat = Pattern::parse(Mode::Hex, "00", false).unwrap();
        let all = find_all(&Snapshot::from_vec(vec![0; MATCH_LIMIT * 5]), &pat, &Token::default());
        assert!(all.len() == MATCH_LIMIT && all.iter().enumerate().all(|(i, m)| m.start == i as u64));
    }
}
