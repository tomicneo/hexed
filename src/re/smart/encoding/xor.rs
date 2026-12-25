//! Simple ciphers: XOR, add, rotate and NOT, recognised by what they decode to.
use super::{Ctx, Suggestion, distinct, hex, insight, quote, size, text};
use crate::re::{patch::Op, smart::Insight};
use std::ops::Range;

/// How far text is followed from the cursor.
const REACH: usize = 2048;
/// Bytes a repeating key is solved on.
const CORE: usize = 256;

/// `op` with `key` (aligned to the start of `range`) turns `range` into text.
struct Guess {
    range: Range<usize>,
    op: Op,
    key: Vec<u8>,
    /// Evidence in quarter bits, net of the cost of the key.
    gain: i32,
    /// The key counts up or down by one per byte.
    rolling: i8,
    wide: bool,
}

pub fn detect(ctx: &Ctx, out: &mut Vec<Insight>) {
    let found = if ctx.selected { in_selection(ctx) } else { at_cursor(ctx) };
    out.extend(found);
}

fn at_cursor(ctx: &Ctx) -> Option<Insight> {
    let (b, at, base) = ctx.window(REACH as u64, REACH as u64);
    let near = &b[at.saturating_sub(8)..b.len().min(at + 8)];
    if near.len() < 8 || distinct(near) < 5 || b[at] == 0 && b.get(at + 1) == Some(&0) {
        return zero_leak(ctx, &b, at, base);
    }
    let (from, to) = island(&b, at);
    let (c, pos) = (&b[from..to], at - from);
    if readable(c, pos) || wide_text(&b, at) {
        return None;
    }
    let need = if ctx.exec { 52 * 4 } else { 30 * 4 };
    let good = |g: &Guess| g.gain >= need && convincing(c, g, false);
    let short = single(c, pos).into_iter().chain(wide(c, pos)).filter(good).max_by_key(|g| g.gain);
    match short.or_else(|| repeating(c, pos).filter(good)) {
        Some(g) => Some(report(c, base + from as u64, g)),
        None => zero_leak(ctx, &b, at, base),
    }
}

/// The bytes around `at` up to the nearest padding, which no cipher leaves inside text.
fn island(b: &[u8], at: usize) -> (usize, usize) {
    let fill = |w: &[u8]| w[..4] == [0; 4] || w.iter().all(|&c| c == w[0]);
    let to = b[at..].windows(8).position(fill).map_or(b.len(), |i| at + i.max(1));
    let from = b[..at].windows(8).rposition(|w| w[4..] == [0; 4] || fill(w)).map_or(0, |i| i + 8);
    (from, to)
}

/// Is this text as it stands? A small key leaves text printable but not language-like.
fn readable(b: &[u8], at: usize) -> bool {
    let (r, gain) = text::extend(b, at, 32, |c, _| c);
    gain > 20 * 4 && literate(&b[r])
}

fn literate(b: &[u8]) -> bool {
    let (n, hits) = text::trigrams(b);
    let bits = text::bits(b);
    bits < 5.2 || bits < 6.0 && hits * 2 >= n || n >= 4 && hits * 4 >= n * 3
}

fn in_selection(ctx: &Ctx) -> Option<Insight> {
    let b = ctx.snap.slice(ctx.focus.start..ctx.focus.end.min(ctx.focus.start + CORE as u64 * 4));
    // Whatever the key, zeroes and repeats stay, and `convincing` turns them down.
    if b.len() < 6 || zeros(&b) || distinct(&b) < 4 || literate(&b) || wide_text(&b, 0) {
        return None;
    }
    let all = 0..b.len();
    let whole = |op, key: Vec<u8>, gain, rolling, wide| Guess { range: all.clone(), op, key, gain, rolling, wide };
    // Rare enough to test each: random keys lose bits on nearly every byte.
    let mut found: Vec<Guess> = vec![];
    let mut keep = |g: Guess| {
        if g.gain >= 20 * 4 {
            found.push(g)
        }
    };
    let mut plain = vec![0; b.len()];
    each_single(|op, key, step, f| {
        // A thousand keys to try, and a wrong one shows within a few words.
        let mut done = 0;
        for (upto, least) in [(48, -48 * 4), (CORE, 0), (b.len(), i32::MIN)] {
            let upto = upto.min(b.len());
            plain.iter_mut().zip(&b[..upto]).enumerate().skip(done).for_each(|(i, (p, &c))| *p = f(c, i as isize));
            if upto < b.len() && text::gain(&plain[..upto]) < least {
                return;
            }
            done = upto;
        }
        keep(whole(op, stepped(key, step, b.len()), text::gain(&plain) - 9 * 4, step, false));
    });
    if b.len() >= 12 && b[1] != 0 && b.iter().skip(1).step_by(2).all(|&c| c == b[1]) {
        let narrow: Vec<u8> = b.iter().step_by(2).map(|&c| c ^ b[1]).collect();
        keep(whole(Op::Xor, vec![b[1]], text::gain(&narrow) + b.len() as i32 * 16 - 32, 0, true));
    }
    let core = &b[..b.len().min(CORE * 2)];
    let mut lengths = periods(core, 48);
    lengths.retain(|&p| (p..=32).step_by(p).all(|d| !repeats(&b, d)));
    if text::printable(&b) {
        lengths.clear();
    }
    for op in [Op::Xor, Op::Sub] {
        let solved: Vec<(Vec<u8>, i32)> = lengths.iter().filter_map(|&p| solve(core, p, op)).collect();
        // Few samples can favour a multiple of the key length, so try what divides the best.
        let n = solved.iter().max_by_key(|s| s.1).filter(|s| op == Op::Xor && s.1 > 0).map_or(0, |s| s.0.len());
        let shorter = (2..=n / 2).filter(|d| n % d == 0 && !lengths.contains(d) && apart(core, *d) < 3.1);
        let shorter: Vec<_> = shorter.filter_map(|d| solve(core, d, op)).collect();
        for (key, gain) in solved.into_iter().chain(shorter) {
            keep(whole(op, key, gain, 0, false));
        }
    }
    found.sort_by_key(|g| -g.gain);
    let g = found.into_iter().take(12).find(|g| convincing(&b, g, true))?;
    let mut i = report(&b, ctx.focus.start, g);
    i.range = Some(ctx.focus.clone());
    if let Some((_, Suggestion::Decode { range, .. })) = &mut i.action {
        *range = ctx.focus.clone();
    }
    Some(i)
}

/// Is the text around `at` UTF-16 already?
fn wide_text(b: &[u8], at: usize) -> bool {
    let near = &b[at.saturating_sub(8)..b.len().min(at + 8)];
    (0..2).any(|p| near.iter().skip(p).step_by(2).filter(|&&c| c == 0).count() * 2 >= near.len() - 2)
}

/// Every one-byte transform: `(op, key, key step, decoder)`.
#[inline(always)]
fn each_single(mut go: impl FnMut(Op, u8, i8, &dyn Fn(u8, isize) -> u8)) {
    for k in 1..=255u8 {
        go(Op::Xor, k, 0, &move |c, _| c ^ k);
        go(Op::Sub, k, 0, &move |c, _| c.wrapping_sub(k));
    }
    for r in 1..8 {
        go(Op::Rol, r, 0, &move |c, _| c.rotate_left(r as u32));
    }
    for k in 0..=255u8 {
        go(Op::Xor, k, 1, &move |c, i| c ^ k.wrapping_add(i as u8));
        go(Op::Xor, k, -1, &move |c, i| c ^ k.wrapping_sub(i as u8));
    }
}

/// The key bytes for `len` bytes of a key that starts at `key` and changes by `step`.
fn stepped(key: u8, step: i8, len: usize) -> Vec<u8> {
    let n = if step == 0 { 1 } else { len.min(256) };
    (0..n).map(|i| key.wrapping_add((i as u8).wrapping_mul(step as u8))).collect()
}

fn single(b: &[u8], at: usize) -> Option<Guess> {
    const LEADERS: usize = 4;
    let m = text::model();
    let (before, after) = (at.checked_sub(1).map(|i| b[i]), b.get(at + 1).copied());
    let mut leaders: Vec<(i32, Op, u8, i8)> = vec![];
    each_single(|op, key, step, f| {
        // Most keys die on the byte itself or on both of its neighbours.
        let c = f(b[at], 0);
        let next = after.map_or(99, |a| m.cost(c, f(a, 1)));
        let last = before.map_or(99, |a| m.cost(f(a, -1), c));
        if m.alone(c) + next.min(last) > 72 {
            return;
        }
        let (_, gain) = text::extend(b, at, 64, f);
        if gain >= 24 * 4 && (leaders.len() < LEADERS || leaders[LEADERS - 1].0 < gain) {
            let i = leaders.partition_point(|l| l.0 >= gain);
            leaders.insert(i, (gain, op, key, step));
            leaders.truncate(LEADERS);
        }
    });
    let follow = |(_, op, key, step): (i32, Op, u8, i8)| {
        let k = |i: isize| key.wrapping_add((i as u8).wrapping_mul(step as u8));
        let (range, gain) = match op {
            Op::Sub => text::extend(b, at, REACH, |c, _| c.wrapping_sub(key)),
            Op::Rol => text::extend(b, at, REACH, |c, _| c.rotate_left(key as u32)),
            _ => text::extend(b, at, REACH, |c, i| c ^ k(i)),
        };
        let first = k(range.start as isize - at as isize);
        // 1024 transforms were tried.
        Guess { key: stepped(first, step, range.len()), range, op, gain: gain - 10 * 4, rolling: step, wide: false }
    };
    // The first of equals, which prefers XOR.
    leaders.into_iter().map(follow).reduce(|a, b| if b.gain > a.gain { b } else { a })
}

/// UTF-16 text under a one-byte key: the key shows in every other byte.
fn wide(b: &[u8], at: usize) -> Option<Guess> {
    [at, at.wrapping_sub(1)].into_iter().find_map(|at| {
        let k = *b.get(at..)?.get(1)?;
        let pair = |i: usize| b.get(i + 1) == Some(&k);
        if k == 0 || !pair(at + 2) || !pair(at + 4) {
            return None;
        }
        let start = (1..REACH / 2).take_while(|n| at >= n * 2 && pair(at - n * 2)).last().map_or(at, |n| at - n * 2);
        let units: Vec<u8> = (0..REACH).map(|n| start + n * 2).take_while(|&i| pair(i)).map(|i| b[i]).collect();
        let (r, gain) = text::extend(&units, (at - start) / 2, REACH, |c, _| c ^ k);
        let range = start + r.start * 2..start + r.end * 2;
        // The key bytes themselves are left out: runs of one value are common.
        Some(Guess { range, op: Op::Xor, key: vec![k], gain, rolling: 0, wide: true })
    })
}

/// Average number of bits that differ between bytes `p` apart.
fn apart(b: &[u8], p: usize) -> f32 {
    let bits: u32 = b.iter().zip(&b[p..]).map(|(x, y)| (x ^ y).count_ones()).sum();
    bits as f32 / (b.len() - p) as f32
}

/// Key lengths under which equal phases look alike, by normalised Hamming distance.
fn periods(b: &[u8], max: usize) -> Vec<usize> {
    let mut d: Vec<(f32, usize)> = (2..=max.min(b.len() / 6))
        .map(|p| {
            (apart(b, p), p)
        })
        .filter(|d| d.0 < 3.1)
        .collect();
    d.sort_by(|a, b| a.0.total_cmp(&b.0));
    d.truncate(3);
    d.into_iter().map(|d| d.1).collect()
}

/// The most text-like key of length `p`, and its gain less the 8 bits per key byte.
fn solve(b: &[u8], p: usize, op: Op) -> Option<(Vec<u8>, i32)> {
    const KEEP: usize = 12;
    // Enough to rank the right key among the first dozen; all of them settle it.
    const SAMPLES: usize = 24;
    const FEW: usize = 8;
    const SOME: usize = 64;
    let samples = (b.len() / p).min(SAMPLES) as i32;
    let comb = if op == Op::Xor { |c: u8, k: u8| c ^ k } else { u8::wrapping_sub };
    let m = text::model();
    // One stray byte per phase, or one in sixteen.
    let budget = 58 * (1 + samples / 16);
    let mut choices: Vec<Vec<(i32, u8)>> = Vec::with_capacity(p);
    // What the best keys may cost in all, and have cost so far.
    let (most, mut spent) = (samples.max(1) * p as i32 * 25, 0);
    for j in 0..p {
        // Cost of samples `r` under `k`, unless too many of them are not text.
        let price = |k: u8, r: Range<usize>| -> Option<i32> {
            let (mut cost, mut over) = (0, 0);
            for &x in b[j..].iter().step_by(p).take(r.end).skip(r.start) {
                let v = m.alone(comb(x, k));
                cost += v;
                over += (v - 38).max(0);
                if over > budget {
                    return None;
                }
            }
            Some(cost)
        };
        // A few samples rule out most keys.
        let mut c: Vec<(i32, u8)> = (0..=255).filter_map(|k| Some((price(k, 0..FEW)?, k))).collect();
        if c.len() > SOME {
            c.select_nth_unstable(SOME);
            c.truncate(SOME);
        }
        c.retain_mut(|c| price(c.1, FEW..SAMPLES).map(|more| c.0 += more).is_some());
        if c.is_empty() {
            return None;
        }
        c.sort_unstable();
        c.truncate(KEEP);
        spent += c[0].0;
        // No byte of text costs less than 14, so the rest cannot make up for this.
        if spent + (p - 1 - j) as i32 * samples * 14 > most {
            return None;
        }
        choices.push(c);
    }
    // Settle each key byte against its neighbours.
    let mut key: Vec<u8> = choices.iter().map(|c| c[0].1).collect();
    let mut plain: Vec<u8> = b.chunks(p).flat_map(|c| c.iter().zip(&key).map(|(&c, &k)| comb(c, k))).collect();
    for round in 0..3 {
        let mut settled = true;
        for j in 0..p {
            let cost = |k: u8| -> i32 {
                (j..b.len())
                    .step_by(p)
                    .map(|i| {
                        let c = comb(b[i], k);
                        let left = if i == 0 { m.alone(c) } else { m.cost(plain[i - 1], c) };
                        left + plain.get(i + 1).map_or(0, |&n| m.cost(c, n))
                    })
                    .sum()
            };
            let k = choices[j].iter().map(|c| c.1).min_by_key(|&k| cost(k)).unwrap_or(key[j]);
            if k != key[j] {
                (key[j], settled) = (k, false);
                (j..b.len()).step_by(p).for_each(|i| plain[i] = comb(b[i], k));
            }
        }
        if settled || round == 0 && text::gain(&plain) < 0 {
            break;
        }
    }
    if op == Op::Xor {
        text::cases(b, &mut key);
        plain.iter_mut().zip(b).enumerate().for_each(|(i, (p, &c))| *p = c ^ key[i % key.len()]);
    }
    let n = shortest(&key);
    key.truncate(n);
    Some((key, text::gain(&plain) - 32 * n as i32))
}

/// The length after which `key` repeats itself.
fn shortest(key: &[u8]) -> usize {
    (1..key.len()).find(|&d| key.len() % d == 0 && key.iter().zip(&key[d..]).all(|(a, b)| a == b)).unwrap_or(key.len())
}

/// Text under a longer key around `at`.
fn repeating(b: &[u8], at: usize) -> Option<Guess> {
    let mut found: Vec<(i32, usize, Range<usize>)> = (2..=32)
        .map(|p| {
            let (r, gain) = text::period(b, at, p, CORE);
            (gain, p, r)
        })
        .filter(|f| f.0 > 36 * 4 && f.2.contains(&at) && f.2.len() >= f.1 * 3)
        .collect();
    // When every distance looks alike, one byte or no key at all is involved.
    let top = found.iter().map(|f| f.0).max()?;
    if found.iter().filter(|f| f.0 * 5 > top * 4).count() > 20 {
        return None;
    }
    // Multiples of the key length score nearly as well as the length itself.
    found.sort_by_key(|f| f.1 as i32 * 16 - f.0);
    found.truncate(2);
    found
        .into_iter()
        .filter_map(|(_, p, r)| {
            let start = r.start.max(at.saturating_sub(CORE / 2));
            let mut core = start..r.end.min(start + CORE);
            let mut best: Option<Guess> = None;
            // The second round learns from all the text that the first one uncovered.
            for _ in 0..2 {
                let Some((key, _)) = solve(&b[core.clone()], p, Op::Xor).filter(|(key, gain)| key.len() > 1 && *gain > 0) else { break };
                let n = key.len() as isize;
                let phase = |i: isize| (i + at as isize - core.start as isize).rem_euclid(n) as usize;
                let (range, gain) = text::extend(b, at, REACH, |c, i| c ^ key[phase(i)]);
                let mut turned = key.clone();
                turned.rotate_left(phase(range.start as isize - at as isize));
                let g = Guess { range: range.clone(), op: Op::Xor, key: turned, gain: gain - 32 * key.len() as i32 - 5 * 4, rolling: 0, wide: false };
                if best.as_ref().is_some_and(|b| b.gain >= g.gain) || !range.contains(&at) {
                    break;
                }
                best = Some(g);
                let promising = best.as_ref().is_some_and(|g| {
                    let (n, hits) = text::trigrams(&decode(b, g));
                    g.gain >= 40 * 4 && hits * 10 >= n * 6
                });
                if !promising {
                    break;
                }
                core = range.start..range.end.min(range.start + 2 * CORE);
            }
            best
        })
        .max_by_key(|g| g.gain)
}

fn decode(b: &[u8], g: &Guess) -> Vec<u8> {
    let mut v = b[g.range.clone()].to_vec();
    crate::re::patch::apply(&mut v, g.op, &g.key);
    if g.wide {
        v = v.into_iter().step_by(2).collect();
    }
    v
}

/// Reject decodings that only exploit the structure of the raw bytes. The limits come from
/// comparing true decodings with those found in fonts, code and metadata (`recall`, `survey`).
fn convincing(b: &[u8], g: &Guess, selected: bool) -> bool {
    let raw = &b[g.range.clone()];
    let plain = decode(b, g);
    let bits = text::bits(&plain);
    let spelling = text::spelling(&plain);
    // A longer key has enough freedom to spell half-words anywhere.
    let fitted = g.key.len() > 1 && g.rolling == 0;
    let spelled = spelling >= if fitted { 12 } else { 6 } * 4;
    let ok = if fitted {
        spelled && !text::printable(raw) && raw.len() >= g.key.len() * 6 && g.gain >= if g.op == Op::Xor { 52 } else { 90 } * 4
    } else {
        spelled || selected && short_string(raw, &plain)
    };
    ok && !zeros(raw)
        && bits < 6.2
        && !repetitive(&plain)
        // Flipping the case of text leaves every word in place.
        && text::trigrams(raw).1 * 2 <= text::trigrams(&plain).1
        && (g.wide || text::bits(raw) > bits + 1.0 && text::best(raw) * 3 < g.gain)
}

/// More zeroes than any cipher would leave.
fn zeros(b: &[u8]) -> bool {
    b.iter().filter(|&&c| c == 0).count() * 8 > b.len()
}

/// Do more than a quarter of the bytes come back after `d`?
fn repeats(b: &[u8], d: usize) -> bool {
    let b = &b[..b.len().min(512)];
    b.iter().zip(b.get(d..).unwrap_or_default()).filter(|(x, y)| x == y).count() * 4 > b.len()
}

/// Someone who selects exactly one short string has vouched for its ends.
fn short_string(raw: &[u8], plain: &[u8]) -> bool {
    !text::printable(raw) && plain.len() <= 32 && text::spelling(plain) >= 4 && text::bits(plain) < 5.2 && text::is_text(plain)
}

/// Tables, fills and unrolled code repeat at a fixed distance far more often than language does.
fn repetitive(b: &[u8]) -> bool {
    let b = &b[..b.len().min(512)];
    let hits = |d: usize| b.iter().zip(&b[d..]).filter(|(x, y)| x == y).count();
    let each: Vec<usize> = (1..=32.min(b.len() / 2)).map(hits).collect();
    let counting = b.windows(2).filter(|w| w[1].abs_diff(w[0]) == 1).count();
    counting * 3 > b.len() || each.iter().any(|&h| h * 4 > b.len()) || each.iter().take(4).sum::<usize>() * 5 > b.len() * 2
}

fn name(op: Op, key: &[u8], rolling: i8) -> String {
    let shown = match key {
        k if rolling != 0 => format!("{:02X}, {} per byte", k[0], if rolling > 0 { "+1" } else { "-1" }),
        k if k.len() > 2 && k.iter().all(|c| c.is_ascii_graphic()) => format!("\"{}\"", String::from_utf8_lossy(k)),
        k if k.len() > 8 => format!("{}… ({} bytes)", hex(&k[..6]), k.len()),
        k => hex(k),
    };
    match op {
        Op::Xor if key == [0xFF] => "Inverted bits".into(),
        Op::Xor => format!("XOR key {shown}"),
        Op::Rol if key == [4] => "Swapped nibbles".into(),
        Op::Rol => format!("Bits rotated right by {}", key[0]),
        _ if key.len() == 1 && key[0] >= 0x80 => format!("Subtracted {:02X} from each byte", key[0].wrapping_neg()),
        _ => format!("Added {shown} to each byte"),
    }
}

fn action(op: Op, key: Vec<u8>, range: Range<u64>) -> Option<(&'static str, Suggestion)> {
    let (op, key) = if op == Op::Xor && key == [0xFF] { (Op::Not, vec![]) } else { (op, key) };
    Some(("Decode", Suggestion::Decode { range, op, key }))
}

fn report(b: &[u8], base: u64, mut g: Guess) -> Insight {
    // Take the encoded terminator along.
    let step = 1 + g.wide as usize;
    if g.key.len() == 1 && g.rolling == 0 && b.get(g.range.end..g.range.end + step).is_some_and(|t| t.iter().all(|&c| c == g.key[0])) && g.op != Op::Rol {
        g.range.end += step;
    }
    // All of the text has a say in the case of its letters, not only the part solved on.
    let fitted = g.key.len() > 1 && g.rolling == 0 && g.op == Op::Xor;
    let sure = if fitted { text::cases(&b[g.range.clone()], &mut g.key) } else { 1.0 };
    g.key.truncate(shortest(&g.key));
    let plain = decode(b, &g);
    let shown = quote(&String::from_utf8_lossy(&plain));
    let range = base + g.range.start as u64..base + g.range.end as u64;
    // What is left to doubt is the odd key byte when each was fitted on few samples.
    let samples = if g.key.len() == 1 || g.rolling != 0 { usize::MAX } else { g.range.len() / g.key.len() };
    let (most, doubt) = match samples {
        0..10 => (0.65, "; short for this key, so check it"),
        10..20 => (0.85, ""),
        _ => (0.97, ""),
    };
    let confidence = (0.65 + text::spelling(&plain) as f32 * 0.005).clamp(0.6, most) * sure;
    let wide = if g.wide { " (UTF-16)" } else { "" };
    let detail = format!("{} decode to {shown}{wide}{doubt}", size(g.range.len() as u64));
    insight("xor", name(g.op, &g.key, g.rolling), detail, range.clone(), confidence, action(g.op, g.key, range))
}

/// Zeroes turn into the key itself, so a repeating pattern in binary data may be one.
/// Believed only if it uncovers an executable or readable text.
fn zero_leak(ctx: &Ctx, b: &[u8], at: usize, base: u64) -> Option<Insight> {
    if ctx.exec {
        return None;
    }
    let repeats = |r: &Range<usize>| -> Option<(usize, usize)> {
        let c = &b[r.clone()];
        let same = |p: usize| c.iter().zip(&c[p..]).filter(|(x, y)| x == y && **x != 0).count();
        let hits: Vec<usize> = (1..=32.min(c.len() / 4)).map(same).collect();
        let top = *hits.iter().max()?;
        (top * 5 >= c.len() * 2).then_some((hits.iter().position(|&h| h * 10 >= top * 9)? + 1, top * 256 / c.len()))
    };
    // Around the cursor, or on one side when it is near the edge of the data.
    let sides = [at.saturating_sub(96)..b.len().min(at + 96), at..b.len().min(at + 64), at.saturating_sub(64)..at];
    let (core, p) = sides.into_iter().filter_map(|r| repeats(&r).map(|(p, share)| (share, r, p))).max_by_key(|s| s.0).map(|(_, r, p)| (r, p))?;
    let c = &b[core.clone()];
    // key[i] applies to file offsets congruent to i.
    let mut key = vec![0; p];
    for j in 0..p {
        let mut n = [0u8; 256];
        c[j..].iter().step_by(p).for_each(|&x| n[x as usize] += 1);
        let k = (0..256).max_by_key(|&k| n[k])?;
        key[((base + (core.start + j) as u64) % p as u64) as usize] = k as u8;
    }
    if key.iter().filter(|&&k| k == 0).count() * 2 >= p {
        return None;
    }
    if let Some(r) = hidden_pe(ctx, &key) {
        let mut turned = key.clone();
        turned.rotate_left((r.start % p as u64) as usize);
        let detail = format!("The key shows where the original is zero; {} decode to MZ and PE headers", size(r.end - r.start));
        return Some(insight("xor", format!("{} over a PE executable", name(Op::Xor, &turned, 0)), detail, r.clone(), 0.99, action(Op::Xor, turned, r)));
    }
    // Strings next to the padding, as in an enciphered configuration block.
    let near = at.saturating_sub(512)..b.len().min(at + 512);
    let phase = |i: usize| ((base + i as u64) % p as u64) as usize;
    let plain: Vec<u8> = near.clone().map(|i| b[i] ^ key[phase(i)]).collect();
    let (text, gain) = text::best_range(&plain);
    let text = near.start + text.start..near.start + text.end;
    let turned = |from: usize| {
        let mut k = key.clone();
        k.rotate_left(phase(from));
        k
    };
    let g = Guess { range: text.clone(), op: Op::Xor, key: turned(text.start), gain: gain - 32 * p as i32, rolling: 0, wide: false };
    if g.gain < 52 * 4 || !convincing(b, &g, false) {
        return None;
    }
    // Everything from the text to the cursor, and on to the end of the zeroes around both.
    let zero = |i: usize| plain[i - near.start] == 0;
    let mut r = text.start.min(at)..text.end.max(at + 1);
    while r.start > near.start && zero(r.start - 1) {
        r.start -= 1;
    }
    while r.end < near.end && zero(r.end) {
        r.end += 1;
    }
    let key = turned(r.start);
    let title = format!("{}, visible in the zero padding", name(Op::Xor, &key, 0));
    let detail = format!("The same key turns nearby bytes into {}", quote(&String::from_utf8_lossy(&decode(b, &g))));
    let range = base + r.start as u64..base + r.end as u64;
    Some(insight("xor", title, detail, range.clone(), 0.93, action(Op::Xor, key, range)))
}

/// An executable under `key` (indexed by offset) that starts at or before the focus.
fn hidden_pe(ctx: &Ctx, key: &[u8]) -> Option<Range<u64>> {
    let (b, _, base) = ctx.window(64 << 10, 4096);
    let p = key.len();
    let phase = (base % p as u64) as usize;
    let mut turned = key.to_vec();
    turned.rotate_left(phase);
    let get = |i: usize| b.get(i).map(|c| c ^ turned[i % p]);
    let word = |i: usize| Some(u32::from_le_bytes([get(i)?, get(i + 1)?, get(i + 2)?, get(i + 3)?]));
    let (mut k, mut found) = (0, None);
    for i in 0..b.len().saturating_sub(64) {
        if b[i] ^ turned[k] == b'M' && get(i + 1) == Some(b'Z') {
            let nt = word(i + 0x3C).unwrap_or(0) as usize;
            if (0x40..4096).contains(&nt) && word(i + nt) == Some(0x4550) {
                found = Some((i, nt));
            }
        }
        k = if k + 1 == p { 0 } else { k + 1 };
    }
    let (start, nt) = found?;
    let sections = word(start + nt + 4)? >> 16;
    let table = start + nt + 24 + (word(start + nt + 20)? & 0xFFFF) as usize;
    let end = (0..sections.min(96) as usize)
        .filter_map(|s| Some(word(table + s * 40 + 16)? as u64 + word(table + s * 40 + 20)? as u64))
        .max()
        .unwrap_or(4096);
    let start = base + start as u64;
    Some(start..(start + end).min(ctx.snap.len())).filter(|r| r.end > ctx.focus.start)
}

