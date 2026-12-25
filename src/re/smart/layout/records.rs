//! Repeating records: how long they are, where they begin and what their columns hold.
//!
//! A stride is scored by how many bits it saves when each column predicts its own bytes from
//! the rows before. Zero-filled data saves nothing, and a multiple of the true stride learns
//! from fewer rows, so neither can win.
use super::{Input, Insight, Suggestion, Win, insight, is_pe, numbers::plausible, printable, textual};
use crate::{core::buffer::Snapshot, re::image::Image};
use std::{ops::Range, sync::LazyLock};

/// Bytes analysed on each side of the cursor.
const NEAR: usize = 1200;
/// Bytes followed on each side once the stride is known.
const FAR: usize = 8192;
const LONGEST: usize = 400;
/// How far back the first record is looked for.
const BACK: u64 = 4 << 20;

/// `log2(n)`, with `log2(0)` as 0.
static LOG: LazyLock<[f32; 8192]> = LazyLock::new(|| std::array::from_fn(|n| (n.max(1) as f32).log2()));

fn lg(n: usize) -> f32 {
    LOG[n & 8191]
}

/// How one column is best predicted.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Model {
    /// No better than the surroundings.
    Free,
    /// Few distinct values.
    Set,
    /// Each row adds this much.
    Step(u8),
}

struct Fit {
    stride: usize,
    /// Bits saved over treating the bytes as unstructured.
    gain: f32,
    /// `gain` as a share of the total.
    share: f32,
}

/// Cost in bits of each byte value given only its overall frequency.
fn costs(x: &[u8]) -> [f32; 256] {
    let mut h = [0usize; 256];
    x.iter().for_each(|&b| h[b as usize] += 1);
    h.map(|c| lg(x.len() + 1) - lg(c))
}

fn column(x: &[u8], cost: &[f32; 256], stride: usize, c: usize, seen: &mut [u16; 256]) -> (f32, Model) {
    let log = &*LOG;
    let lg = |n: usize| log[n & 8191];
    let (mut set, mut step, mut hits, mut n) = (0.0f32, 0.0f32, 0usize, 0usize);
    let (mut last, mut delta) = (0u8, 0u8);
    for i in (c..x.len()).step_by(stride) {
        let b = x[i];
        let g = cost[b as usize];
        let k = seen[b as usize] as usize;
        set += if k == 0 { -lg(n + 1) } else { g - lg(n + 1) + lg(k) };
        seen[b as usize] += 1;
        let d = b.wrapping_sub(last);
        if n >= 2 {
            let total = lg(2 * n);
            if d == delta {
                step += g + lg(2 * hits + 1) - total;
                hits += 1;
            } else {
                step += lg(2 * (n - 2 - hits) + 1) - total;
            }
        }
        (last, delta) = (b, d);
        n += 1;
    }
    for i in (c..x.len()).step_by(stride) {
        seen[x[i] as usize] = 0;
    }
    // Naming the model costs log2(3) bits.
    if step > set && step > 0.0 && delta != 0 {
        (step - 1.6, Model::Step(delta))
    } else if set > 0.0 {
        (set - 1.6, Model::Set)
    } else {
        (-1.6, Model::Free)
    }
}

fn gain(x: &[u8], cost: &[f32; 256], stride: usize) -> f32 {
    let mut seen = [0; 256];
    (0..stride).map(|c| column(x, cost, stride, c, &mut seen).0).sum()
}

/// Similarity of the data to itself `lag` bytes later, ignoring the most common byte.
fn echo(x: &[u8], common: u8, lag: usize) -> f32 {
    let (a, b) = (&x[..x.len() - lag], &x[lag..]);
    let (mut same, mut either, mut both) = (0u32, 0u32, 0u32);
    for (a, b) in a.chunks(255).zip(b.chunks(255)) {
        let (mut s, mut e, mut t) = (0u8, 0u8, 0u8);
        for (&p, &q) in a.iter().zip(b) {
            let (u, v) = (p != common, q != common);
            s += (p == q && u) as u8;
            e += (u | v) as u8;
            t += (u & v) as u8;
        }
        same += s as u32;
        either += e as u32;
        both += t as u32;
    }
    if either == 0 { 0.0 } else { (same + both) as f32 / either as f32 }
}

fn best_stride(x: &[u8]) -> Option<Fit> {
    if x.len() < 48 {
        return None;
    }
    let cost = costs(x);
    let common = (0..256).min_by(|&a, &b| cost[a].total_cmp(&cost[b]))? as u8;
    let rare = x.iter().filter(|&&b| b != common).count();
    if rare < 32 || x.iter().filter(|&&b| textual(b)).count() * 100 > x.len() * 92 {
        return None;
    }
    // UTF-16 text repeats every two bytes, and so at every even distance.
    for odd in 0..2 {
        let pairs = x[odd..].chunks_exact(2);
        let (n, zero) = (pairs.len(), |c: &[u8]| c[1] == 0 && c[0] == 0);
        let wide = pairs.clone().filter(|c| textual(c[0]) && c[1] == 0).count();
        if wide * 4 > n && (wide + pairs.filter(|c| zero(c)).count()) * 10 > n * 8 {
            return None;
        }
    }
    let total: f32 = x.iter().map(|&b| cost[b as usize]).sum();
    // Compressed or encrypted: nothing to find, and the common case in packed files.
    if x.len() > 1024 && total > 7.6 * x.len() as f32 {
        return None;
    }
    let longest = LONGEST.min(x.len() / 4);
    let scores: Vec<f32> = (0..=longest).map(|l| if l < 3 { 0.0 } else { echo(x, common, l) }).collect();
    // Real strides stand out clearly, so code and noise can stop here.
    let typical = scores[3..].iter().sum::<f32>() / (longest - 2) as f32;
    let peak = scores[3..].iter().fold(0.0, |a: f32, &b| a.max(b));
    if peak < 1.4 * typical || peak < typical + 0.2 {
        return None;
    }
    let mut order: Vec<usize> = (3..=longest).collect();
    // Shorter first among equals: multiples of the stride score alike.
    let key = |l: usize| scores[l] - l as f32 * 1e-4;
    if order.len() > 5 {
        order.select_nth_unstable_by(4, |&a, &b| key(b).total_cmp(&key(a)));
        order.truncate(5);
    }
    let shortest = *order.iter().min()?;
    for d in [2, 3] {
        if shortest % d == 0 && shortest / d >= 3 && !order.contains(&(shortest / d)) {
            order.push(shortest / d);
        }
    }
    let tried: Vec<(usize, f32)> = order.into_iter().map(|l| (l, gain(x, &cost, l))).collect();
    let top = tried.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1))?;
    // A multiple may win by a hair when values happen to alternate.
    let (stride, gain_bits) = tried.into_iter().filter(|t| top.0 % t.0 == 0 && t.1 >= 0.92 * top.1).min_by_key(|t| t.0).unwrap_or(top);
    // Arrays of plain numbers repeat at every multiple of their size.
    let plain = [2, 4, 8].into_iter().filter(|&d| d < stride && stride % d == 0).map(|d| gain(x, &cost, d)).fold(0.0, f32::max);
    if gain_bits < 1.12 * plain {
        return None;
    }
    // Locally similar data gains at every stride; records only at their own.
    let control = gain(x, &cost, stride - 1).max(gain(x, &cost, stride + 1)).max(0.0);
    let net = gain_bits - control;
    (net > 48.0 && gain_bits > 1.5 * control && net > 0.1 * total).then_some(Fit { stride, gain: net, share: net / total })
}

/// Column statistics around the cursor, used to test whether further rows belong.
struct Table<'a> {
    b: &'a [u8],
    stride: usize,
    cost: [f32; 256],
    models: Vec<Model>,
    counts: Vec<u16>,
    trained: Range<usize>,
}

impl<'a> Table<'a> {
    fn new(b: &'a [u8], trained: Range<usize>, stride: usize) -> Self {
        let x = &b[trained.clone()];
        let cost = costs(x);
        let mut seen = [0; 256];
        // Columns are numbered by absolute index so that any row start works.
        let mut models = vec![Model::Free; stride];
        for c in 0..stride {
            models[(trained.start + c) % stride] = column(x, &cost, stride, c, &mut seen).1;
        }
        let mut counts = vec![0u16; stride * 256];
        for (i, &v) in x.iter().enumerate() {
            counts[(trained.start + i) % stride * 256 + v as usize] += 1;
        }
        Self { b, stride, cost, models, counts, trained }
    }

    /// Evidence in bits that byte `i` belongs to the table.
    fn byte(&self, i: usize) -> f32 {
        // A row must not vouch for itself.
        self.judge(self.b, i, i % self.stride, self.trained.contains(&i))
    }

    /// The same for byte `i` of any data, given its column.
    fn judge(&self, b: &[u8], i: usize, c: usize, own: bool) -> f32 {
        let v = b[i];
        let g = self.cost[v as usize];
        match self.models[c] {
            Model::Free => 0.0,
            Model::Step(d) => {
                let prev = i.checked_sub(self.stride).is_some_and(|p| v.wrapping_sub(b[p]) == d);
                let next = b.get(i + self.stride).is_some_and(|n| n.wrapping_sub(v) == d);
                if prev || next { g } else { -2.0 }
            }
            Model::Set => {
                let own = own as usize;
                let rows = self.trained.len() / self.stride + 1 - own;
                match self.counts[c * 256 + v as usize] as usize - own {
                    0 => -lg(rows + 1),
                    k => g - lg(rows + 1) + lg(k),
                }
            }
        }
    }

    /// Typical evidence for a row the models were trained on.
    fn usual(&self) -> f32 {
        let rows = self.trained.len() / self.stride;
        self.trained.clone().take(rows * self.stride).map(|i| self.byte(i)).sum::<f32>() / rows.max(1) as f32
    }

    fn row(&self, i: usize) -> f32 {
        (i..i + self.stride).map(|i| self.byte(i)).sum()
    }

    /// Rows around `at`, as indices into `b`, counted from there. Ends open to more data are
    /// marked.
    fn extent(&self, at: usize) -> Option<(Range<usize>, bool, bool)> {
        let s = self.stride;
        let least = 0.2 * self.usual().max(0.0);
        let good = |i: usize| i + s <= self.b.len() && self.row(i) > least;
        // The cursor's own row may be cut by the edge of the window.
        let mid = at.min(self.b.len().checked_sub(s)?);
        if !good(mid) {
            return None;
        }
        let far = FAR / s;
        let up = (1..=far).take_while(|k| mid.checked_sub(k * s).is_some_and(good)).count();
        let down = (1..=far).take_while(|k| good(mid + k * s)).count();
        let (from, mut to) = (mid - up * s, mid + (down + 1) * s);
        // Rows were counted from the cursor, so the end may hold part of another record.
        let (mut sum, mut best) = (0.0, (0.0, 0));
        for k in 0..s.min(self.b.len() - to) {
            sum += self.byte(to + k);
            if sum > best.0 {
                best = (sum, k + 1);
            }
        }
        to += best.1;
        Some((from..to, up == far, down == far))
    }

    /// File offset of the first record, when it can be found: `from` is the first row seen,
    /// at whatever point of a record the cursor happened to be, and `open` says that the
    /// table goes on before it.
    fn start(&self, snap: &Snapshot, w: &Win, from: usize, open: bool) -> Option<u64> {
        let s = self.stride as u64;
        if !open {
            let (mut sum, mut best) = (0.0, (0.0, 0));
            for k in 1..=self.stride.min(from) {
                sum += self.byte(from - k);
                if sum > best.0 {
                    best = (sum, k);
                }
            }
            return Some(w.off(from - best.1));
        }
        let least = 0.2 * self.usual().max(0.0);
        let c = from % self.stride;
        let row = |k: u64| {
            let Some(p) = w.off(from).checked_sub(k * s).filter(|&p| p >= w.bounds.start) else { return false };
            let lead = s.min(p) as usize;
            let b = snap.slice(p - lead as u64..p + 2 * s);
            b.len() >= lead + self.stride && (0..self.stride).map(|i| self.judge(&b, lead + i, (c + i) % self.stride, false)).sum::<f32>() > least
        };
        // One odd row does not end a table.
        let good = |k: u64| (k..k + 3).any(row);
        let (mut near, mut far) = (0, 1);
        while good(far) {
            (near, far) = (far, far * 2);
            if near * s > BACK {
                return None;
            }
        }
        while far - near > 1 {
            let mid = near.midpoint(far);
            if good(mid) { near = mid } else { far = mid }
        }
        let last = (near..near + 3).rev().find(|&k| k == 0 || row(k))?;
        let top = w.off(from) - last * s;
        // The first rows know best what comes before them, and they are the same ones wherever
        // the cursor is.
        let base = top.saturating_sub(s).max(w.bounds.start);
        let b = snap.slice(base..w.bounds.end.min(top + s + (NEAR as u64).max(12 * s)));
        let first = (top - base) as usize + self.stride;
        if b.len() < first + 4 * self.stride {
            return Some(top);
        }
        let t = Table::new(&b, first..b.len(), self.stride);
        let (mut sum, mut best) = (0.0, (0.0, first));
        for i in (0..first).rev() {
            sum += t.byte(i);
            if sum > best.0 {
                best = (sum, i);
            }
        }
        Some(base + best.1 as u64)
    }
}

struct Records {
    stride: usize,
    /// Where rows were seen, counted from the cursor.
    rows: Range<usize>,
    /// File offset of the first record, if it was found.
    start: Option<u64>,
    open: bool,
    fit: Fit,
}

fn find(snap: &Snapshot, w: &Win) -> Option<Records> {
    let mut near = w.cur.saturating_sub(NEAR)..w.b.len().min(w.cur + NEAR);
    for _ in 0..3 {
        let Some(fit) = best_stride(&w.b[near.clone()]) else {
            // The table may be a small part of what we looked at.
            let half = near.len() / 5;
            near = w.cur.saturating_sub(half).max(near.start)..near.end.min(w.cur + half);
            continue;
        };
        let s = fit.stride;
        if s >= 32 && (0..2).any(|k| waveform(&w.b[near.start + k..near.end], w.le)) {
            return None;
        }
        let t = Table::new(&w.b, near.clone(), s);
        let (r, up, down) = t.extent(w.cur)?;
        if !r.contains(&w.cur) || r.len() < s * if s > 64 { 9 } else { 8 } {
            return None;
        }
        let inside = r.start.max(near.start)..r.end.min(near.end);
        if inside.len() * 4 < near.len() * 3 && inside.len() >= 48 {
            // Judge the table by itself, without its surroundings.
            near = inside;
            continue;
        }
        return Some(Records { stride: s, start: t.start(snap, w, r.start, up || r.start < s && w.at > w.bounds.start), open: down, rows: r, fit });
    }
    None
}

/// Sampled signals are periodic without being made of records.
fn waveform(x: &[u8], le: bool) -> bool {
    let v: Vec<i32> = x.chunks_exact(2).map(|c| if le { i16::from_le_bytes([c[0], c[1]]) } else { i16::from_be_bytes([c[0], c[1]]) } as i32).collect();
    let mean = v.iter().sum::<i32>() / v.len().max(1) as i32;
    let spread: i64 = v.iter().map(|s| (s - mean).abs() as i64).sum();
    let mut seen = v.clone();
    seen.sort_unstable();
    seen.dedup();
    // Mono or stereo.
    seen.len() * 12 > v.len() && [1, 2].iter().any(|&lag| v.windows(lag + 1).map(|p| (p[lag] - p[0]).abs() as i64).sum::<i64>() * 2 < spread)
}

#[derive(Clone, PartialEq, Debug)]
struct Field {
    at: usize,
    ty: &'static str,
    count: usize,
    name: &'static str,
    /// What to call it in a sentence. Empty for plain numbers and padding.
    say: &'static str,
}

/// Assign a type to every column from the values it takes.
fn fields(b: &[u8], rows: &[usize], stride: usize, le: bool, image: Option<&Image>, mapped: bool) -> Vec<Field> {
    let val = |r: usize, at: usize, n: usize| super::uint(&b[r + at..r + at + n], le).unwrap_or(0);
    let all = |at: usize, n: usize| rows.iter().map(|&r| val(r, at, n)).collect::<Vec<u64>>();
    let kinds = |v: &[u64]| {
        let mut v = v.to_vec();
        v.sort_unstable();
        v.dedup();
        v.len()
    };
    let zero = |at: usize| rows.iter().all(|&r| b[r + at] == 0);
    let need = rows.len().div_ceil(2);
    let used = |v: &[u64]| v.iter().filter(|&&v| v != 0).count();
    let address = |v: &[u64], base: u64| {
        let Some(img) = image else { return false };
        // Small numbers fall inside an image by chance; demand variety and exact hits.
        if base != 0 && !(kinds(v) >= 6 && v.iter().filter(|&&v| v != 0 && img.name_at(v.wrapping_add(base)).is_some()).count() * 4 >= used(v)) {
            return false;
        }
        let ok = |a: u64| img.sections.iter().any(|s| s.name != "headers" && s.va != 0 && a >= s.va && a - s.va < s.vsize);
        used(v) >= need && kinds(v) > 1 && v.iter().all(|&v| v == 0 || v >= 0x1000 && ok(v.wrapping_add(base)))
    };
    let mut out: Vec<Field> = vec![];
    let mut at = 0;
    while at < stride {
        let left = stride - at;
        let fits = |n: usize| left >= n && at % n == 0;
        let wide = |n: usize| fits(n) || stride % 4 != 0 && left >= n;
        let mut put = |ty, count, name, say, len: usize| {
            out.push(Field { at, ty, count, name, say });
            len
        };
        // Fixed-size text: printable, then zeroes to the end.
        let text = {
            let len = |r: usize| b[r + at..r + stride].iter().take_while(|&&c| printable(c)).count();
            let lens: Vec<usize> = rows.iter().map(|&r| len(r)).collect();
            let max = lens.iter().copied().max().unwrap_or(0);
            let padded = rows.iter().zip(&lens).all(|(&r, &n)| b[r + at + n..r + at + max].iter().all(|&c| c == 0));
            let typical = lens.iter().sum::<usize>() / rows.len().max(1);
            (max >= 4 && typical >= 3 && padded && kinds(&lens.iter().map(|&l| l as u64).collect::<Vec<_>>()) + kinds(&all(at, 1)) > 2).then(|| {
                let more = (at + max..stride).take_while(|&c| zero(c)).count();
                // Zeroes up to the next aligned field belong to the text.
                max + if (at + max + more) % 4 == 0 || at + max + more == stride { more } else { more.min((4 - (at + max) % 4) % 4) }
            })
        };
        if let Some(n) = text {
            at += put("char", n, "text", "text", n);
            continue;
        }
        let zeroes = (at..stride).take_while(|&c| zero(c)).count();
        if zeroes > 0 && (zeroes == left || zeroes >= 4 && at % 4 == 0) {
            let n = if zeroes == left { left } else { zeroes / 4 * 4 };
            at += put("u8", n, "pad", "", n);
            continue;
        }
        if fits(8) {
            let v = all(at, 8);
            if image.is_some_and(|i| i.arch.ptr_size() == 8) && address(&v, 0) {
                at += put("x64", 1, "ptr", "pointer", 8);
                continue;
            }
            if v.iter().all(|v| (119_600_000_000_000_000..137_000_000_000_000_000).contains(v)) && kinds(&v) > 1 {
                at += put("filetime", 1, "time", "FILETIME", 8);
                continue;
            }
            if v.iter().all(|&v| plausible(f64::from_bits(v))) && kinds(&v) > 3 && v.iter().filter(|&&v| v != 0).count() >= need {
                at += put("f64", 1, "value", "f64", 8);
                continue;
            }
        }
        if wide(4) && mapped {
            let v = all(at, 4);
            if image.is_some_and(|i| is_pe(i) && address(&v, i.base)) {
                at += put("x32", 1, "rva", "RVA", 4);
                continue;
            }
        }
        if fits(4) {
            let v = all(at, 4);
            let distinct = kinds(&v);
            let (min, max) = (v.iter().copied().min().unwrap_or(0), v.iter().copied().max().unwrap_or(0));
            if image.is_some_and(|i| i.arch.ptr_size() == 4) && max >= 0x1_0000 && address(&v, 0) {
                at += put("x32", 1, "ptr", "pointer", 4);
                continue;
            }
            if distinct > 3 && used(&v) >= need && v.iter().all(|&v| plausible(f32::from_bits(v as u32) as f64)) {
                at += put("f32", 1, "value", "f32", 4);
                continue;
            }
            // 2005 to 2035, and close together compared to the full range.
            if min >= 0x41B0_0000 && max < 0x7A00_0000 && distinct > 3 && max - min < 0x0600_0000 && kinds(&v.iter().map(|v| v & 0xFF).collect::<Vec<_>>()) > distinct / 2 {
                at += put("time32", 1, "time", "timestamp", 4);
                continue;
            }
            // Bytes of one number vary less towards the significant end.
            let k = [0, 1, 2, 3].map(|c| kinds(&all(at + if le { c } else { 3 - c }, 1)));
            let halves = k[2] > k[1] + 1 || k[2] > 1 && k[1] == 1 && k[0] > 1 || k[0] == 1 && k[1] == 1 && k[2] > 1;
            if !halves {
                let steady = v.windows(2).all(|p| p[1].wrapping_sub(p[0]) == v[1].wrapping_sub(v[0])) && distinct > 1;
                at += match () {
                    _ if distinct == 1 => put("x32", 1, "fixed", "", 4),
                    _ if steady => put("u32", 1, "index", "counter", 4),
                    _ if max < 0x100 && distinct <= 8 && rows.len() >= 2 * distinct => put("u32", 1, "kind", "small enum", 4),
                    _ if max >= 0x100_0000 => put("x32", 1, "field", "", 4),
                    _ => put("u32", 1, "field", "", 4),
                };
                continue;
            }
        }
        // Packed layouts put a wide number anywhere; its high bytes stay zero.
        if stride % 4 != 0 && left >= 4 && !zero(at) && if le { zero(at + 2) && zero(at + 3) } else { false } {
            at += put("u32", 1, "field", "", 4);
            continue;
        }
        if (fits(2) || stride % 2 != 0 && left >= 2 && le && !zero(at) && zero(at + 1)) && {
            let (hi, lo) = if le { (at + 1, at) } else { (at, at + 1) };
            kinds(&all(hi, 1)) <= kinds(&all(lo, 1))
        } {
            at += put("u16", 1, "field", "", 2);
            continue;
        }
        at += put("u8", 1, "field", "", 1);
    }
    // Long rows of undistinguished values are pixels or lookup tables, not dozens of fields.
    let dull = |f: &Field| f.say.is_empty() && f.name != "pad";
    let mut merged: Vec<Field> = vec![];
    for run in out.chunk_by(|a, b| dull(a) && dull(b)) {
        if run.len() > 12 {
            let end = out.iter().map(|f| f.at).find(|&a| a > run[run.len() - 1].at).unwrap_or(stride);
            merged.push(Field { at: run[0].at, ty: "u8", count: end - run[0].at, name: "data", say: "" });
        } else {
            merged.extend_from_slice(run);
        }
    }
    merged
}

fn source(fields: &[Field], le: bool, native: bool, rows: usize) -> String {
    let mut s = String::from("struct Record {\n");
    for f in fields {
        let wide = !matches!(f.ty, "char" | "u8" | "x8");
        // Say it only when the current setting would get it wrong.
        let order = if !wide || le && native { "" } else if le { "le " } else { "be " };
        let count = if f.count > 1 || f.ty == "char" || f.name == "pad" { format!("[{}]", f.count) } else { String::new() };
        s += &format!("    {order}{} {}_{:02X}{count};\n", f.ty, f.name, f.at);
    }
    s + &format!("}}\n\nRecord records[{rows}];\n")
}

/// Column counts the hex view offers that line these records up, if 16 does not already.
fn columns(stride: usize) -> Option<u16> {
    [8, 24, 32, 48, 64].into_iter().find(|c| c % stride == 0 && stride != 8 && stride != 4).map(|c| c as u16)
}

pub fn detect(input: &Input, w: &Win, out: &mut Vec<Insight>) {
    let snap = input.snap;
    let Some(found) = find(snap, w) else { return };
    let s = found.stride;
    if s == 4 || s < 3 {
        return;
    }
    let image = input.image.map(|i| &**i);
    let le = w.le;
    // Where the first record begins, or any one when the table goes too far back.
    let mut top = found.start.unwrap_or(w.off(found.rows.start));
    // Padding before the table looks like its zero columns. The zero that a counter starts
    // from is the first record's own.
    let head = snap.slice(top..top + 4 * s as u64);
    let value = |i: usize| super::uint(head.get(i..i + 4)?, le);
    let counts = |i: usize| matches!((value(i + s), value(i + 2 * s), value(i + 3 * s)), (Some(a), Some(b), Some(c)) if a != 0 && b == 2 * a && c == 3 * a);
    let zeroes = (0..s / 4).take_while(|i| value(i * 4) == Some(0)).count();
    let skip = (0..zeroes).find(|i| counts(i * 4)).unwrap_or(zeroes);
    top += skip as u64 * 4;
    if s % 4 == 0 {
        let n = if s % 8 == 0 && image.is_some_and(|i| i.arch.ptr_size() == 8) { 8 } else { 4 };
        top += (n - (top - w.origin.min(top)) % n) % n;
    }
    // Rows further up than the window are only counted.
    let above = w.at.saturating_sub(top).div_ceil(s as u64);
    let start = (top + above * s as u64 - w.at) as usize;
    let count = found.rows.end.saturating_sub(start) / s;
    if count < 4 || w.cur < start {
        return;
    }
    let row = (w.cur - start) / s;
    let first = row.saturating_sub(16).min(count.saturating_sub(32));
    let rows: Vec<usize> = (first..count.min(first + 32)).map(|k| start + k * s).collect();
    let fields = fields(&w.b, &rows, s, le, image, w.mapped);
    let plain = fields.iter().filter(|f| f.name != "pad").count();
    // An array of plain numbers or pointers is no record.
    let block = fields.iter().any(|f| f.name == "data");
    if plain < 2 && !block || s == 8 && image.is_some_and(|i| i.arch.ptr_size() == 8 && w.mapped) && rows.iter().any(|&r| w.uint(r, 8, le).is_some_and(|v| v > 0x1_0000 && image.is_some_and(|i| i.va_to_offset(v).is_some()))) {
        return;
    }
    let mut said: Vec<&str> = vec![];
    for f in fields.iter().filter(|f| !f.say.is_empty()) {
        if !said.contains(&f.say) {
            said.push(f.say);
        }
    }
    let total = above as usize + count;
    let range = top..top + (total * s) as u64;
    let known = found.start.is_some();
    let more = if found.open || !known { "At least " } else { "" };
    let holds = if said.is_empty() || said == ["small enum"] { String::new() } else { format!("; columns hold {}", said.join(", ")) };
    let from = if known { format!(" from {:X}", range.start) } else { ", the first out of reach".into() };
    let detail = format!("{more}{total} rows{from}{holds}");
    let confidence = 0.67 + 0.09 * (found.fit.share * 4.0).min(1.0) + 0.05 * (found.fit.gain / 600.0).min(1.0) + 0.05 * (total as f32 / 24.0).min(1.0);
    let (base, n) = if total <= 512 { (range.start, total) } else { (w.off(start + row * s), (count - row).min(512)) };
    let template = Suggestion::Template { base, source: source(&fields, le, le, n) };
    let title = format!("{s}-byte records");
    match columns(s) {
        Some(c) => {
            out.push(insight("layout.records", title, detail, range.clone(), confidence, Some((&format!("Use {c} columns"), Suggestion::Columns(c)))));
            if said.len() >= 2 && known {
                let list = said.join(", ");
                out.push(insight("layout.fields", format!("Record of {plain} fields"), format!("Columns hold {list}"), range, confidence - 0.08, Some(("Apply template", template))));
            }
        }
        // Without the first record, the template could start in the middle of one.
        None => out.push(insight("layout.records", title, detail, range, confidence, known.then_some(("Apply template", template)))),
    }
}

#[cfg(test)]
pub fn stride_of(x: &[u8]) -> Option<usize> {
    best_stride(x).map(|f| f.stride)
}
