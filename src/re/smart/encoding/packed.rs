//! Compressed streams, accepted only when the header checks out and the contents decode.
use super::{Ctx, Suggestion, distinct, hex, insight, le32, quote, size, text};
use crate::re::smart::Insight;
use miniz_oxide::inflate::{
    TINFLStatus,
    core::{DecompressorOxide, decompress, inflate_flags as flag},
};

/// Decoded bytes looked at per stream.
const PREVIEW: usize = 32 << 10;
/// The same for a selection, which has to decode in full.
const WHOLE: usize = 256 << 10;
/// How far back a header is looked for.
const BACK: usize = 4096;
/// Compressed bytes made available to a decoder.
const AHEAD: usize = 256 << 10;

pub struct Stream {
    pub name: &'static str,
    /// Compressed length, when the end was reached.
    packed: Option<usize>,
    /// Decompressed length, when known.
    unpacked: Option<u64>,
    /// Compressed bytes known to belong to the stream.
    covered: usize,
    /// First decoded bytes, if this format was decoded.
    head: Vec<u8>,
    /// Why it is believed.
    proof: String,
    confidence: f32,
    /// Backed by a checksum or an exact structural walk.
    pub sure: bool,
}

pub fn detect(ctx: &Ctx, out: &mut Vec<Insight>) {
    let (b, at, base) = ctx.window(BACK as u64, AHEAD as u64);
    let found = probe(&b[at..]).map(|s| (at, s)).or_else(|| if ctx.selected { bare(ctx, &b[at..]).map(|s| (at, s)) } else { enclosing(&b, at) });
    let Some((start, s)) = found else { return };
    let title = match (s.packed, s.unpacked) {
        (Some(p), Some(u)) => format!("{}, {} to {}", s.name, size(p as u64), size(u)),
        (Some(p), None) => format!("{}, {}", s.name, size(p as u64)),
        _ => s.name.to_string(),
    };
    let shown = match &s.head {
        h if h[..h.len().min(12)].iter().all(|&x| x == 0) => String::new(),
        h if text::is_text(&h[..h.len().min(64)]) => format!("; decodes to {}", quote(&String::from_utf8_lossy(h))),
        h => format!("; decodes to {}", hex(&h[..h.len().min(12)])),
    };
    let from = base + start as u64;
    let range = from..from + s.packed.unwrap_or(s.covered) as u64;
    let action = match s.packed {
        Some(_) => ("Select stream", Suggestion::Select(range.clone())),
        None => ("Go to start", Suggestion::Goto(from)),
    };
    // Pointless when already there.
    let action = Some(action).filter(|a| a.1 != Suggestion::Goto(ctx.focus.start) && a.1 != Suggestion::Select(ctx.focus.clone()));
    out.push(insight("compressed", title, format!("{}{shown}", s.proof), range, s.confidence, action));
}

/// The nearest stream that starts before `at` and reaches it.
fn enclosing(b: &[u8], at: usize) -> Option<(usize, Stream)> {
    let lo = at.saturating_sub(BACK);
    (lo..at).rev().filter(|&i| looks_like(&b[i..])).take(4).find_map(|i| probe(&b[i..]).filter(|s| i + s.packed.unwrap_or(s.covered) > at).map(|s| (i, s)))
}

/// Cheap signature test.
fn looks_like(b: &[u8]) -> bool {
    match b {
        [0x78, 0x01 | 0x5E | 0x9C | 0xDA, x, ..] => x & 6 != 6,
        [0x1F, 0x8B, 8, ..] | [0x28, 0xB5, 0x2F, 0xFD, ..] | [0x04, 0x22, 0x4D, 0x18, ..] | [0x5D, 0, 0, _, _, ..] => true,
        _ => false,
    }
}

/// A stream with a header at the start of `b`.
pub fn probe(b: &[u8]) -> Option<Stream> {
    if !looks_like(b) {
        return b.get(1).filter(|&h| h & 0xF0 == 0xB0).and_then(|_| lznt1(b));
    }
    match b[0] {
        0x78 => zlib(b),
        0x1F => gzip(b),
        0x28 => zstd(b),
        0x04 => lz4_frame(b),
        _ => lzma(b),
    }
}

/// Streams without a header, tried only on a selection that they must fill exactly.
fn bare(ctx: &Ctx, b: &[u8]) -> Option<Stream> {
    let n = ctx.len();
    let b = b.get(..n).filter(|b| b.len() >= 24 && !text::printable(b))?;
    let whole = |name, unpacked: Option<u64>, head: Vec<u8>| {
        Some(Stream { name, packed: Some(n), unpacked, covered: n, head, proof: "Decodes and ends exactly with the selection".into(), confidence: 0.93, sure: true })
    };
    let d = inflate(b, 0, WHOLE);
    if d.done && d.used == n && d.out.len() > 16 {
        return whole("Raw deflate stream", Some(d.out.len() as u64), d.out);
    }
    let o = lz4_block(b)?;
    whole("LZ4 block", Some(o.len() as u64), o)
}

struct Inflated {
    out: Vec<u8>,
    used: usize,
    done: bool,
    failed: bool,
    adler: Option<u32>,
}

fn inflate(b: &[u8], flags: u32, limit: usize) -> Inflated {
    let mut out = vec![0; limit];
    let mut d = DecompressorOxide::new();
    let flags = flags | flag::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF | flag::TINFL_FLAG_HAS_MORE_INPUT;
    let (status, used, n) = decompress(&mut d, b, &mut out, 0, flags);
    out.truncate(n);
    let failed = !matches!(status, TINFLStatus::Done | TINFLStatus::HasMoreOutput | TINFLStatus::NeedsMoreInput);
    Inflated { out, used, done: status == TINFLStatus::Done, failed, adler: d.adler32() }
}

fn zlib(b: &[u8]) -> Option<Stream> {
    let read = |limit| inflate(b, flag::TINFL_FLAG_PARSE_ZLIB_HEADER | flag::TINFL_FLAG_COMPUTE_ADLER32, limit);
    let mut d = read(PREVIEW);
    if !d.done && !d.failed && distinct(&d.out) < 4 {
        // An image that starts out blank says nothing until later.
        d = read(WHOLE);
    }
    let name = "zlib stream";
    if d.done {
        d.adler?;
        let proof = "Adler-32 matches".into();
        return Some(Stream { name, packed: Some(d.used), unpacked: Some(d.out.len() as u64), covered: d.used, head: d.out, proof, confidence: 0.99, sure: true });
    }
    partial(name, d, b, 0)
}

/// Deflate data is dense with ways to fail, so a long clean stretch is proof enough.
fn partial(name: &'static str, d: Inflated, b: &[u8], header: usize) -> Option<Stream> {
    let body = &b[header..header + d.used.min(256)];
    // Mostly zero input also decodes cleanly, to nothing.
    if d.failed || d.out.len() < 1024 || d.used < 64 || distinct(body) * 5 < body.len() * 2 || distinct(&d.out) < 4 {
        return None;
    }
    let proof = format!("Valid header, first {} decode cleanly", size(d.out.len() as u64));
    Some(Stream { name, packed: None, unpacked: None, covered: header + d.used, head: d.out, proof, confidence: 0.95, sure: true })
}

fn gzip(b: &[u8]) -> Option<Stream> {
    let flags = *b.get(3)?;
    if flags & 0xE0 != 0 {
        return None;
    }
    let mut at = 10;
    if flags & 4 != 0 {
        at += 2 + u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]) as usize;
    }
    let mut file = String::new();
    for bit in [8, 16] {
        if flags & bit != 0 {
            let n = b.get(at..)?.iter().take(1024).position(|&c| c == 0)?;
            if bit == 8 {
                file = String::from_utf8_lossy(&b[at..at + n]).into_owned();
            }
            at += n + 1;
        }
    }
    at += (flags as usize & 2) & 2;
    let d = inflate(b.get(at..)?, 0, PREVIEW);
    let named = if file.is_empty() { String::new() } else { format!(", file name {}", quote(&file)) };
    if d.done {
        let end = at + d.used;
        let n = d.out.len() as u64;
        let ok = le32(b, end)? == crc32fast::hash(&d.out) && le32(b, end + 4)? as u64 == n;
        return ok.then(|| Stream {
            name: "gzip stream",
            packed: Some(end + 8),
            unpacked: Some(n),
            covered: end + 8,
            head: d.out,
            proof: format!("CRC-32 and length match{named}"),
            confidence: 0.99,
            sure: true,
        });
    }
    let mut s = partial("gzip stream", d, b, at)?;
    s.proof += &named;
    Some(s)
}

fn walked(name: &'static str, packed: Option<usize>, unpacked: Option<u64>, blocks: usize, b: &[u8]) -> Option<Stream> {
    let proof = match packed {
        Some(_) => format!("Header valid, {blocks} block{} walked to the end", if blocks == 1 { "" } else { "s" }),
        None if blocks > 0 => format!("Header valid, {blocks} block{} walked", if blocks == 1 { "" } else { "s" }),
        None => "Header valid".into(),
    };
    let confidence = if packed.is_some() || blocks > 1 { 0.98 } else { 0.9 };
    Some(Stream { name, packed, unpacked, covered: packed.unwrap_or(b.len()), head: vec![], proof, confidence, sure: packed.is_some() })
}

fn zstd(b: &[u8]) -> Option<Stream> {
    let d = *b.get(4)?;
    let single = d & 0x20 != 0;
    if d & 0x08 != 0 {
        return None;
    }
    let mut at = 5 + !single as usize + [0, 1, 2, 4][d as usize & 3];
    let n = match d >> 6 {
        0 => single as usize,
        s => 1 << s,
    };
    let field = b.get(at..at + n)?;
    let total = field.iter().rev().fold(0u64, |a, &x| a << 8 | x as u64) + if n == 2 { 256 } else { 0 };
    at += n;
    let mut blocks = 0;
    let end = loop {
        let Some(h) = b.get(at..at + 3) else { break None };
        let h = u32::from_le_bytes([h[0], h[1], h[2], 0]);
        let (kind, len) = (h >> 1 & 3, (h >> 3) as usize);
        if kind == 3 || len > 128 << 10 {
            return None;
        }
        at += 3 + if kind == 1 { 1 } else { len };
        blocks += 1;
        if h & 1 == 1 {
            at += (d as usize & 4) & 4;
            break (at <= b.len()).then_some(at);
        }
    };
    walked("Zstandard frame", end, (n > 0).then_some(total), blocks, b)
}

fn xxh32(b: &[u8]) -> u32 {
    // Seed 0 and under 16 bytes, which is all a frame header needs.
    let mut h = 0x165667B1u32.wrapping_add(b.len() as u32);
    let words = b.chunks_exact(4);
    let rest = words.remainder();
    for w in words {
        h = h.wrapping_add(u32::from_le_bytes([w[0], w[1], w[2], w[3]]).wrapping_mul(0xC2B2AE3D)).rotate_left(17).wrapping_mul(0x27D4EB2F);
    }
    for &x in rest {
        h = h.wrapping_add((x as u32).wrapping_mul(0x165667B1)).rotate_left(11).wrapping_mul(0x9E3779B1);
    }
    h = (h ^ h >> 15).wrapping_mul(0x85EBCA77);
    h = (h ^ h >> 13).wrapping_mul(0xC2B2AE3D);
    h ^ h >> 16
}

fn lz4_frame(b: &[u8]) -> Option<Stream> {
    let flags = *b.get(4)?;
    let at = 6 + (flags & 8) as usize + (flags as usize & 1) * 4;
    if flags >> 6 != 1 || (xxh32(b.get(4..at)?) >> 8) as u8 != *b.get(at)? {
        return None;
    }
    let total = (flags & 8 != 0).then(|| b[6..14].iter().rev().fold(0u64, |a, &x| a << 8 | x as u64));
    let (mut at, mut blocks) = (at + 1, 0);
    let end = loop {
        let Some(n) = le32(b, at) else { break None };
        at += 4;
        if n == 0 {
            at += (flags & 4) as usize;
            break (at <= b.len()).then_some(at);
        }
        let n = (n & 0x7FFF_FFFF) as usize;
        if n > 4 << 20 {
            return None;
        }
        at += n + (flags as usize >> 4 & 1) * 4;
        blocks += 1;
    };
    walked("LZ4 frame", end, total, blocks, b)
}

fn lzma(b: &[u8]) -> Option<Stream> {
    let dict = le32(b, 1)?;
    let total = b.get(5..13)?.iter().rev().fold(0u64, |a, &x| a << 8 | x as u64);
    let known = total != u64::MAX;
    // The range coder always starts with a zero byte.
    let shape = dict.is_power_of_two() && (1 << 16..=1 << 28).contains(&dict) && b.get(13) == Some(&0);
    if !shape || known && !(32..1 << 32).contains(&total) || distinct(b.get(14..46)?) < 24 {
        return None;
    }
    let proof = format!("Default lc/lp/pb, {} MB dictionary, range coder starts with zero", (dict >> 20).max(1));
    Some(Stream { name: "LZMA stream", packed: None, unpacked: known.then_some(total), covered: b.len().min(46), head: vec![], proof, confidence: 0.93, sure: false })
}

/// One LZNT1 chunk body, or `None` if it is malformed.
fn lznt1_chunk(mut b: &[u8], out: &mut Vec<u8>) -> Option<()> {
    let start = out.len();
    while let Some((&flags, rest)) = b.split_first() {
        b = rest;
        for bit in 0..8 {
            if b.is_empty() {
                break;
            }
            if flags >> bit & 1 == 0 {
                out.push(b[0]);
                b = &b[1..];
            } else {
                let w = u16::from_le_bytes([b[0], *b.get(1)?]) as usize;
                b = &b[2..];
                let pos = out.len() - start;
                // The split between distance and length moves with the position.
                let shift = 12 - ((pos.max(1) as u32 - 1) >> 4).checked_ilog2().map_or(0, |n| n + 1);
                let (dist, len) = ((w >> shift) + 1, (w & ((1 << shift) - 1)) + 3);
                if dist > pos {
                    return None;
                }
                for _ in 0..len {
                    out.push(out[out.len() - dist]);
                }
            }
            if out.len() - start > 4096 {
                return None;
            }
        }
    }
    Some(())
}

fn lznt1(b: &[u8]) -> Option<Stream> {
    let (mut at, mut chunks, mut out) = (0, 0, vec![]);
    let end = loop {
        let Some(h) = b.get(at..at + 2) else { break (at == b.len()).then_some(at) };
        let h = u16::from_le_bytes([h[0], h[1]]);
        if h == 0 {
            break Some(at + 2);
        }
        if h >> 12 & 7 != 3 {
            break Some(at);
        }
        // Every chunk but the last holds exactly 4 KB.
        if out.len() % 4096 != 0 {
            return None;
        }
        let Some(body) = b.get(at + 2..at + 3 + (h & 0xFFF) as usize) else { break None };
        if h >> 15 == 1 {
            lznt1_chunk(body, &mut out)?;
        } else {
            out.extend(body);
        }
        at += 2 + body.len();
        chunks += 1;
        if out.len() >= PREVIEW {
            break None;
        }
    };
    let last = out.len() % 4096;
    if chunks == 0 || out.len() < 256 || chunks == 1 && last != 0 && !out.windows(8).any(text::is_text) || out.len() < at * 5 / 4 {
        return None;
    }
    // Plain strings can decode by luck, to long runs of one letter.
    if chunks == 1 && crate::core::stats::histogram(&out).iter().any(|&c| c * 4 > out.len() as u64) {
        return None;
    }
    let proof = format!("{chunks} chunk{} cleanly", if chunks == 1 { " decodes" } else { "s decode" });
    let n = out.len() as u64;
    Some(Stream { name: "LZNT1 data", packed: end, unpacked: end.map(|_| n), covered: at, head: out, proof, confidence: if chunks > 1 { 0.97 } else { 0.9 }, sure: chunks > 1 })
}

/// Most bytes a raw LZ4 block may expand to, which is checked while the user waits.
const UNPACKED: usize = 2 << 20;

/// A raw LZ4 block that ends exactly with `b` and contains real matches.
fn lz4_block(b: &[u8]) -> Option<Vec<u8>> {
    let (mut i, mut out, mut matches) = (0, vec![], 0);
    let long = |i: &mut usize, n: usize| -> Option<usize> {
        let mut n = n;
        if n == 15 {
            loop {
                let x = *b.get(*i)?;
                *i += 1;
                n += x as usize;
                if x != 255 {
                    break;
                }
            }
        }
        Some(n)
    };
    loop {
        let token = *b.get(i)?;
        i += 1;
        let lit = long(&mut i, (token >> 4) as usize)?;
        out.extend(b.get(i..i + lit)?);
        i += lit;
        if i == b.len() {
            // The format ends in at least five literals.
            return (lit >= 5 && matches >= 8 && out.len() * 4 > b.len() * 5).then_some(out);
        }
        let dist = u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
        i += 2;
        let len = long(&mut i, (token & 15) as usize)? + 4;
        if dist == 0 || dist > out.len() || out.len() + len > UNPACKED {
            return None;
        }
        // A match may overlap itself: every copy doubles what repeats.
        let from = out.len() - dist;
        let end = out.len() + len;
        while out.len() < end {
            out.extend_from_within(from..out.len().min(from + end - out.len()));
        }
        matches += 1;
    }
}


#[cfg(test)]
pub fn unpacked(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = vec![];
    lznt1_chunk(b.get(2..)?, &mut out)?;
    Some(out)
}
