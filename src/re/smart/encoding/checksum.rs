//! Checksum fields: a 32-bit value that is the CRC, Adler-32 or word sum of its neighbours.
//!
//! A CRC can be run forwards from the value and compared at every byte, and backwards from
//! the value until the initial state appears, so all ranges that touch the field cost one
//! pass each. That is some 30,000 comparisons per field, or one chance match in 100,000
//! fields, so a match also needs a boundary that makes sense.
use super::{Ctx, Suggestion, distinct, insight, le32, size, text};
use crate::re::smart::Insight;
use std::{ops::Range, sync::OnceLock};

/// Bytes tried on each side of a field.
const REACH: usize = 2048;
/// Shortest range believed.
const MIN: usize = 8;

const POLYS: [(&str, u32); 2] = [("CRC-32", 0xEDB8_8320), ("CRC-32C", 0x82F6_3B78)];

struct Table {
    fwd: [u32; 256],
    /// Index whose entry has a given top byte, for running backwards.
    back: [u8; 256],
}

pub fn crc_table(poly: u32) -> [u32; 256] {
    std::array::from_fn(|i| (0..8).fold(i as u32, |c, _| c >> 1 ^ if c & 1 == 1 { poly } else { 0 }))
}

fn tables() -> &'static [Table; 2] {
    static T: OnceLock<[Table; 2]> = OnceLock::new();
    T.get_or_init(|| {
        POLYS.map(|(_, poly)| {
            let fwd = crc_table(poly);
            let mut back = [0; 256];
            fwd.iter().enumerate().for_each(|(i, v)| back[(v >> 24) as usize] = i as u8);
            Table { fwd, back }
        })
    })
}

pub fn warm() {
    tables();
}

pub fn detect(ctx: &Ctx, out: &mut Vec<Insight>) {
    if ctx.selected && ctx.len() > 4 {
        return beside_selection(ctx, out);
    }
    if ctx.exec {
        return;
    }
    let (b, at, base) = ctx.window(REACH as u64 + 8, REACH as u64 + 32);
    // The field starts at the cursor, or contains it when aligned.
    let aligned = at.wrapping_sub((ctx.focus.start & 3) as usize);
    let mut starts = vec![at];
    if !ctx.selected && aligned < at {
        starts.push(aligned);
    }
    for f in starts {
        if stated(ctx, &b, f, base, out) {
            return;
        }
        if let Some((name, r)) = field(&b, f) {
            let Some((why, confidence)) = delimited(ctx, &b, f, &r, base) else { continue };
            let side = if r.start > f { "following" } else { "preceding" };
            let gap = if r.start > f { r.start - f - 4 } else { f - r.end };
            let n = r.len() as u64;
            let range = base + r.start as u64..base + r.end as u64;
            let skip = if gap > 0 { format!(", {gap} bytes away") } else { String::new() };
            let detail = format!("The value matches over {:X}..{:X}{skip}; {why}", range.start, range.end);
            let at = base + f as u64;
            let action = Some(("Select covered bytes", Suggestion::Select(range)));
            out.push(insight("checksum", format!("{name} of the {side} {}", size(n)), detail, at..at + 4, confidence, action));
            return;
        }
    }
}

/// Ranges too long to search but stated by the file: up to its end, all that came before,
/// or as long as a neighbouring length field says.
fn stated(ctx: &Ctx, b: &[u8], f: usize, base: u64, out: &mut Vec<Insight>) -> bool {
    const MOST: u64 = 256 << 10;
    let Some(v) = b.get(f..f + 4).and_then(|v| <[u8; 4]>::try_from(v).ok()).filter(|v| random_looking(*v)) else { return false };
    let at = base + f as u64;
    let len = ctx.snap.len();
    let near = [f.wrapping_sub(8), f.wrapping_sub(4), f + 4, f + 8].into_iter().filter_map(|p| le32(b, p)).flat_map(|v| [v, v.swap_bytes()]);
    let mut lens: Vec<u64> = near.map(u64::from).filter(|n| (REACH as u64..=MOST).contains(n)).collect();
    lens.dedup();
    let whole = |s: u64| s + MOST >= len && s + REACH as u64 <= len;
    let mut ranges: Vec<Range<u64>> = [4, 8, 12, 16].iter().map(|d| at + d).flat_map(|s| lens.iter().map(move |n| s..s + n).chain(whole(s).then_some(s..len))).collect();
    if (REACH as u64..=MOST).contains(&at) {
        ranges.push(0..at);
    }
    let hit = ranges.into_iter().filter(|r| r.end <= len).find(|r| {
        let c = crc32fast::hash(&ctx.snap.slice(r.clone()));
        c == u32::from_le_bytes(v) || c == u32::from_be_bytes(v)
    });
    let Some(r) = hit else { return false };
    let n = r.end - r.start;
    let title = format!("CRC-32 of {} {}", if r.start > at { "the following" } else { "all preceding" }, size(n));
    let detail = format!("The value matches over {:X}..{:X}", r.start, r.end);
    out.push(insight("checksum", title, detail, at..at + 4, 0.99, Some(("Select covered bytes", Suggestion::Select(r)))));
    true
}

/// Why the covered range `r` of the field at `f` ends where it does, and what that is worth.
fn delimited(ctx: &Ctx, b: &[u8], f: usize, r: &Range<usize>, base: u64) -> Option<(&'static str, f32)> {
    let far = if r.start > f { r.end } else { r.start };
    let edge = base + far as u64;
    if edge == 0 || edge == ctx.snap.len() {
        return Some(("it ends at the edge of the file", 0.98));
    }
    // A length next to the field or in front of the range, perhaps counting a header word.
    let n = r.len() as u32;
    let near = [f.wrapping_sub(8), f.wrapping_sub(4), f + 4, f + 8, r.start.wrapping_sub(8), r.start.wrapping_sub(4)];
    let sized = near.iter().filter(|&&p| p != f).filter_map(|&p| b.get(p..p.checked_add(4)?)).any(|w| {
        let w = [w[0], w[1], w[2], w[3]];
        [u32::from_le_bytes(w), u32::from_be_bytes(w)].iter().any(|&v| [n, n.wrapping_sub(4), n.wrapping_sub(8), n + 4, n + 8].contains(&v))
    });
    if sized {
        return Some(("a length field agrees", 0.99));
    }
    let outside = if r.start > f { b.get(far..far + 4) } else { b.get(far.wrapping_sub(4)..far) };
    let inside = if r.start > f { b[far - 1] } else { b[far] };
    if outside.is_some_and(|w| w == [0; 4] || w == [0xFF; 4]) && inside != outside.map_or(0, |w| w[0]) {
        return Some(("it is delimited by padding", 0.95));
    }
    (n <= 256 && n % 4 == 0).then_some(("no length field seen", 0.7))
}

/// Could be a hash: small numbers, pointers and fills are not.
fn random_looking(v: [u8; 4]) -> bool {
    distinct(&v) >= 3 && v.iter().filter(|&&x| x == 0 || x == 0xFF).count() < 2
}

/// The algorithm and range that produce the field at `f`.
fn field(b: &[u8], f: usize) -> Option<(&'static str, Range<usize>)> {
    let v: [u8; 4] = b.get(f..f + 4)?.try_into().ok()?;
    if !random_looking(v) {
        return None;
    }
    let targets = [u32::from_le_bytes(v), u32::from_be_bytes(v)];
    let solid = |r: &Range<usize>| r.len() >= MIN && distinct(&b[r.clone()]) >= 4;
    // Directly after the field, or after one or two more header words.
    for s in [f + 4, f + 8] {
        if let Some((name, r)) = b.get(s..b.len().min(s + REACH)).and_then(|d| forward(d, targets)).map(|(n, len)| (n, s..s + len)).filter(|h| solid(&h.1)) {
            return Some((name, r));
        }
    }
    for e in [f, f.wrapping_sub(4)] {
        if let Some((name, r)) = b.get(e.saturating_sub(REACH)..e).and_then(|d| backward(d, targets)).map(|(n, len)| (n, e - len..e)).filter(|h| solid(&h.1)) {
            return Some((name, r));
        }
    }
    None
}

/// Shortest prefix of `d`, at least `MIN` long, with one of the target checksums.
fn forward(d: &[u8], [le, be]: [u32; 2]) -> Option<(&'static str, usize)> {
    let t = tables();
    let (mut c0, mut c1) = (!0u32, !0u32);
    let (mut a, mut s) = (1u32, 0u32);
    for (i, &x) in d.iter().enumerate() {
        c0 = c0 >> 8 ^ t[0].fwd[(c0 as u8 ^ x) as usize];
        c1 = c1 >> 8 ^ t[1].fwd[(c1 as u8 ^ x) as usize];
        a += x as u32;
        a -= if a >= 65521 { 65521 } else { 0 };
        s += a;
        s -= if s >= 65521 { 65521 } else { 0 };
        let ad = s << 16 | a;
        let hit = |v: u32| (v == !c0) as u8 | ((v == !c1) as u8) << 1 | ((v == ad) as u8) << 2;
        let h = hit(le) | hit(be);
        if h != 0 && i + 1 >= MIN {
            let name = [POLYS[0].0, POLYS[1].0, "Adler-32"][h.trailing_zeros() as usize];
            return Some((name, i + 1));
        }
    }
    None
}

/// Shortest suffix of `d` with one of the target checksums.
fn backward(d: &[u8], targets: [u32; 2]) -> Option<(&'static str, usize)> {
    let t = tables();
    for v in targets {
        let mut c = [!v; 2];
        let (mut a, mut s) = (v & 0xFFFF, v >> 16);
        let adler = a < 65521 && s < 65521;
        for (i, &x) in d.iter().rev().enumerate() {
            for (k, c) in c.iter_mut().enumerate() {
                let t = &t[k];
                let j = t.back[(*c >> 24) as usize];
                *c = (*c ^ t.fwd[j as usize]) << 8 | (j ^ x) as u32;
            }
            s = if s >= a { s - a } else { s + 65521 - a };
            a = if a >= x as u32 { a - x as u32 } else { a + 65521 - x as u32 };
            if i + 1 >= MIN {
                if let Some(k) = c.iter().position(|&c| c == !0) {
                    return Some((POLYS[k].0, i + 1));
                }
                if adler && a == 1 && s == 0 {
                    return Some(("Adler-32", i + 1));
                }
            }
        }
    }
    None
}

/// CRC-16 variants in the wild: `(name, polynomial, initial value, reflected, final xor)`.
const CRC16: [(&str, u16, u16, bool, u16); 6] = [
    ("CRC-16/CCITT-FALSE", 0x1021, 0xFFFF, false, 0),
    ("CRC-16/XMODEM", 0x1021, 0, false, 0),
    ("CRC-16/X-25", 0x8408, 0xFFFF, true, 0xFFFF),
    ("CRC-16/KERMIT", 0x8408, 0, true, 0),
    ("CRC-16/ARC", 0xA001, 0, true, 0),
    ("CRC-16/MODBUS", 0xA001, 0xFFFF, true, 0),
];

fn crc16(b: &[u8], &(_, poly, init, reflected, last): &(&str, u16, u16, bool, u16)) -> u16 {
    let step = |c: u16| if reflected { c >> 1 ^ if c & 1 == 1 { poly } else { 0 } } else { c << 1 ^ if c >> 15 == 1 { poly } else { 0 } };
    b.iter().fold(init, |c, &x| (0..8).fold(c ^ if reflected { x as u16 } else { (x as u16) << 8 }, |c, _| step(c))) ^ last
}

/// The user delimited a block: is its checksum right next to it?
fn beside_selection(ctx: &Ctx, out: &mut Vec<Insight>) {
    let r = &ctx.focus;
    // Summed again on every step of a drag, so there is a limit.
    if r.end - r.start > 256 << 10 {
        return;
    }
    let b = ctx.snap.slice(r.clone());
    if b.len() < MIN || distinct(&b) < 4 {
        return;
    }
    let after = ctx.snap.slice(r.end..r.end + 4);
    let before = ctx.snap.slice(r.start.saturating_sub(4)..r.start);
    let mut push = |name: &str, r: Range<u64>, side: &str, confidence| {
        let detail = format!("The {} bytes {side} the selection hold the checksum of its {}", r.end - r.start, size(b.len() as u64));
        out.push(insight("checksum", format!("{name} {side} the selection"), detail, r.clone(), confidence, Some(("Select checksum", Suggestion::Select(r)))));
    };
    let crc = crc32fast::hash(&b);
    let (mut c, mut a, mut s) = (!0u32, 1u32, 0u32);
    if b.len() <= 64 << 10 {
        for &x in &*b {
            c = c >> 8 ^ tables()[1].fwd[(c as u8 ^ x) as usize];
            a = (a + x as u32) % 65521;
            s = (s + a) % 65521;
        }
    }
    let words = |f: fn([u8; 4]) -> u32| b.chunks_exact(4).fold(0u32, |a, w| a.wrapping_add(f([w[0], w[1], w[2], w[3]])));
    // Two or three words can add up to a neighbour by design, as offsets and sizes do.
    let sum = |f| if b.len() % 4 == 0 && b.chunks_exact(4).filter(|w| **w != [0; 4]).count() >= 4 { words(f) } else { 0 };
    let bytes = b.iter().fold(0u32, |a, &x| a.wrapping_add(x as u32));
    let known = [
        ("CRC-32", crc, 0.99),
        ("CRC-32 (not inverted)", !crc, 0.99),
        ("CRC-32C", !c, 0.99),
        ("Adler-32", s << 16 | a, 0.99),
        ("32-bit word sum", sum(u32::from_le_bytes), 0.85),
        ("32-bit word sum", sum(u32::from_be_bytes), 0.85),
        ("Negated 32-bit word sum", sum(u32::from_le_bytes).wrapping_neg(), 0.85),
        ("Byte sum", bytes, 0.7),
    ];
    for (side, w, at) in [("after", &after, r.end), ("before", &before, r.start.saturating_sub(4))] {
        let Ok(w4) = <[u8; 4]>::try_from(&**w) else { continue };
        let (le, be) = (u32::from_le_bytes(w4), u32::from_be_bytes(w4));
        if let Some(k) = known.iter().find(|k| k.1 > 0xFF && (k.1 == le || k.1 == be)) {
            return push(k.0, at..at + 4, side, k.2);
        }
        let (v, at) = if side == "after" { ([w4[0], w4[1]], at) } else { ([w4[2], w4[3]], at + 2) };
        let (le, be) = (u16::from_le_bytes(v), u16::from_be_bytes(v));
        // Sixteen bits and a dozen variants: one chance match in 3000 selections.
        if b.len() <= 1024
            && !ctx.exec
            && !text::printable(&b)
            && v[0] != v[1]
            && !v.contains(&0)
            && !v.contains(&0xFF)
            && let Some(k) = CRC16.iter().find(|k| [le, be].contains(&crc16(&b, k)))
        {
            return push(k.0, at..at + 2, side, 0.65);
        }
    }
}

#[cfg(test)]
pub fn adler(b: &[u8]) -> u32 {
    let (a, s) = b.iter().fold((1u32, 0u32), |(a, s), &x| ((a + x as u32) % 65521, (s + a + x as u32) % 65521));
    s << 16 | a
}
