//! ASCII and UTF-16LE string extraction.
use crate::core::{
    buffer::Snapshot,
    jobs::Token,
    search::{bits, chunked},
};
use rayon::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub offset: u64,
    /// Length in bytes.
    pub len: u64,
    pub wide: bool,
    pub text: String,
}

const CHUNK: u64 = 64 << 10;
/// Read past the end of a chunk, enough to hold the shown text of a string that starts there.
const TAIL: u64 = 2 * TEXT_LIMIT as u64;
const TEXT_LIMIT: usize = 512;
pub const HIT_LIMIT: usize = 500_000;

fn ok(b: u8) -> bool {
    (0x20..0x7F).contains(&b) || b == b'\t'
}

pub fn extract(snap: &Snapshot, min: usize, token: &Token) -> Vec<Hit> {
    extract_chunked(snap, min, CHUNK, HIT_LIMIT, token)
}

fn extract_chunked(snap: &Snapshot, min: usize, chunk: u64, limit: usize, token: &Token) -> Vec<Hit> {
    token.set_total(snap.len());
    let found = AtomicUsize::new(0);
    let parts = chunked(0..snap.len(), chunk, token, || found.load(Relaxed) >= limit, |base| {
        let mut out = Vec::new();
        scan(snap, base, chunk, min.max(1), token, &mut out);
        found.fetch_add(out.len(), Relaxed);
        out
    });
    if token.cancelled() {
        // Nobody wants the result, and freeing it takes longer than anything else here.
        parts.into_par_iter().for_each(drop);
        return vec![];
    }
    let mut all = Vec::with_capacity(parts.iter().map(Vec::len).sum());
    parts.into_iter().for_each(|mut p| all.append(&mut p));
    all.truncate(limit);
    all
}

/// One bit for each byte that is text, and for each that is text followed by a zero byte.
///
/// On these maps the many runs too short to report cost nothing.
fn maps(b: &[u8]) -> (Vec<u64>, Vec<u64>) {
    let (blocks, rest) = b.as_chunks::<64>();
    let mut last = [1; 64];
    last[..rest.len()].copy_from_slice(rest);
    let blocks = || blocks.iter().chain([&last]);
    let text: Vec<u64> = blocks().map(|c| bits(&c.map(|b| ok(b) as u8))).collect();
    let mut wide: Vec<u64> = blocks().map(|c| bits(&c.map(|b| (b == 0) as u8))).collect();
    for i in 0..wide.len() {
        wide[i] = text[i] & (wide[i] >> 1 | wide.get(i + 1).unwrap_or(&0) << 63);
    }
    (text, wide)
}

/// How many characters of `step` bytes follow each other from bit `i` on.
fn run(map: &[u64], mut i: usize, step: usize) -> usize {
    let (start, between) = (i, if step == 2 { 0xAAAA_AAAA_AAAA_AAAA } else { 0 });
    while let Some(w) = map.get(i / 64) {
        // What the shift brings in from above the word does not count.
        let left = 64 - i % 64;
        let ones = ((w >> (i % 64) | between).trailing_ones() as usize).min(left).next_multiple_of(step);
        i += ones;
        if ones < left {
            break;
        }
    }
    (i - start) / step
}

/// Bits at which at least `min` characters of `step` bytes follow each other, for word `w`.
/// Very long minimums are only checked in part.
fn runs(map: &[u64], w: usize, step: usize, min: usize) -> u64 {
    if map[w] == 0 {
        return 0;
    }
    let mut x = map[w] as u128 | (*map.get(w + 1).unwrap_or(&0) as u128) << 64;
    let (want, mut have) = (min.min(32), 1);
    while have < want {
        let more = have.min(want - have);
        x &= x >> (more * step);
        have += more;
    }
    x as u64
}

/// Report the strings that start in `base..base + chunk`.
fn scan(snap: &Snapshot, base: u64, chunk: u64, min: usize, token: &Token, out: &mut Vec<Hit>) {
    // What makes a start depends on up to three bytes before it.
    let lead = base.min(3);
    let from = base - lead;
    let b = snap.slice(from..base + chunk + TAIL);
    let own = lead as usize..((lead + chunk) as usize).min(b.len());
    let (text, wide) = maps(&b);
    for w in 0..own.end.div_ceil(64) {
        let (mut narrow, mut pairs) = (runs(&text, w, 1, min), runs(&wide, w, 2, min));
        if narrow | pairs == 0 {
            continue;
        }
        let before = |map: &[u64], n: usize| map[w] << n | if w > 0 { map[w - 1] >> (64 - n) } else { 0 };
        narrow &= !before(&text, 1);
        // Right after text, this is the last character of an ASCII string and its terminator.
        // That one is skipped, so the next pair can start a string; otherwise it continues one.
        pairs &= !before(&text, 1) & !(before(&wide, 2) & !before(&text, 3));
        let mut starts = narrow | pairs;
        while starts != 0 {
            let bit = starts & starts.wrapping_neg();
            starts ^= bit;
            let i = w * 64 + bit.trailing_zeros() as usize;
            if !own.contains(&i) {
                continue;
            }
            for (map, step) in [(&text, 1), (&wide, 2)] {
                if [narrow, pairs][step - 1] & bit == 0 {
                    continue;
                }
                let mut n = run(map, i, step);
                if i + (n + 1) * step > b.len() {
                    n += continued(snap, from + (i + n * step) as u64, step, token);
                }
                if n >= min {
                    let shown = &b[i..i + n.min(TEXT_LIMIT) * step];
                    let shown = if step == 1 { shown.to_vec() } else { shown.iter().step_by(2).copied().collect() };
                    out.push(Hit { offset: from + i as u64, len: (n * step) as u64, wide: step == 2, text: String::from_utf8(shown).unwrap_or_default() });
                }
            }
        }
    }
}

/// Length of the rest of a string that runs past what was read of it.
fn continued(snap: &Snapshot, mut at: u64, step: usize, token: &Token) -> usize {
    let mut total = 0;
    while !token.cancelled() {
        let b = snap.slice(at..at + CHUNK);
        // A file can be one string, so whole chunks of text have to pass quickly.
        let bad = if step == 1 {
            b.iter().fold(0, |bad, &c| bad | !ok(c) as u8)
        } else {
            b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).fold(0, |bad, c| bad | !(c < 0x80 && ok(c as u8)) as u8)
        };
        if bad != 0 || (b.len() as u64) < CHUNK {
            let (text, wide) = maps(&b);
            return total + run(if step == 1 { &text } else { &wide }, 0, step);
        }
        total += b.len() / step;
        at += CHUNK;
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(v: Vec<u8>) -> Vec<(u64, bool, String)> {
        extract(&Snapshot::from_vec(v), 4, &Token::default()).into_iter().map(|h| (h.offset, h.wide, h.text)).collect()
    }

    #[test]
    fn finds_both_encodings() {
        let mut v = b"\x01hello\x00abc\x00".to_vec();
        v.extend("wide!".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(run(v), [(1, false, "hello".into()), (11, true, "wide!".into())]);
    }

    #[test]
    fn string_across_chunks_reported_once() {
        let mut v = vec![0u8; CHUNK as usize + 64];
        let at = CHUNK as usize - 3;
        v[at..at + 8].copy_from_slice(b"boundary");
        assert_eq!(run(v), [(at as u64, false, "boundary".into())]);
    }

    /// What `extract` must return, read off the bytes one at a time.
    fn naive(b: &[u8], min: usize) -> Vec<Hit> {
        let text = |i: usize| b.get(i).is_some_and(|&c| ok(c));
        let pair = |i: usize| text(i) && b.get(i + 1) == Some(&0);
        let mut out = vec![];
        let mut push = |i: usize, n: usize, wide: bool| {
            let step = 1 + wide as usize;
            let text = (0..n.min(TEXT_LIMIT)).map(|k| b[i + k * step] as char).collect();
            if n >= min {
                out.push(Hit { offset: i as u64, len: (n * step) as u64, wide, text });
            }
            i + n * step
        };
        let mut i = 0;
        while i < b.len() {
            let n = (i..).take_while(|&k| text(k)).count();
            i = if n > 0 { push(i, n, false) } else { i + 1 };
        }
        let mut i = 0;
        while i < b.len() {
            let n = (0..).take_while(|k| pair(i + k * 2)).count();
            i = match n {
                0 => i + 1,
                // The end of an ASCII string and its terminator.
                _ if i > 0 && text(i - 1) => i + 2,
                _ => push(i, n, true),
            };
        }
        out.sort_by_key(|h| h.offset);
        out
    }

    #[test]
    fn agrees_with_a_naive_scan() {
        let mut seed = 0x2545F4914F6CDD1Du64;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n
        };
        for round in 0..3000 {
            let len = rnd(900);
            let mut v = Vec::new();
            while v.len() < len {
                let long = rnd(8) == 0;
                match rnd(6) {
                    0 => (0..rnd(9)).for_each(|_| v.push(rnd(256) as u8)),
                    1 => v.extend(vec![b'a'; rnd(if long { 700 } else { 12 })]),
                    2 => v.extend(b"w\0".repeat(rnd(if long { 300 } else { 12 }))),
                    3 => v.extend(vec![0; rnd(if long { 200 } else { 4 })]),
                    4 => (0..rnd(20)).for_each(|_| v.push([0, b'x', 1][rnd(3)])),
                    _ => v.push(b'\t'),
                }
            }
            let snap = Snapshot::from_vec(v.clone());
            let min = [1, 2, 4, 5, 33, 100][rnd(6)];
            let want = naive(&v, min);
            for (chunk, limit) in [(CHUNK, usize::MAX), (1 + rnd(200) as u64, usize::MAX), (64, 1 + rnd(5))] {
                let got = extract_chunked(&snap, min, chunk, limit, &Token::default());
                assert_eq!(got, want[..want.len().min(limit)], "round {round}, chunk {chunk}, limit {limit}, min {min}");
            }
        }
    }

    #[test]
    fn one_string_as_long_as_the_file() {
        let n = CHUNK as usize * 3 + 77;
        for (unit, wide) in [(&b"a"[..], false), (b"a\0", true)] {
            let hits = extract(&Snapshot::from_vec(unit.repeat(n)), 4, &Token::default());
            assert_eq!(hits.iter().map(|h| (h.offset, h.len, h.wide, h.text.len())).collect::<Vec<_>>(), [(0, (n * unit.len()) as u64, wide, TEXT_LIMIT)]);
        }
        assert!(extract(&Snapshot::from_vec(vec![0; n]), 4, &Token::default()).is_empty());
    }
}
