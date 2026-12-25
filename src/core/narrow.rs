//! Finding a value by how it changes: every place that fits, then only those that still do.
use super::{
    jobs::Token,
    search::{MATCH_LIMIT, Number, Pattern, find_overlapping},
};
use crate::dbg::{Memory, Region, SharedMemory};
use rayon::prelude::*;
use std::{
    ops::Range,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

/// Places followed at most, 12 bytes each. Of something more common only the first are shown.
const MANY: usize = 8_000_000;
/// Places found before the others hear of them.
const SOME: usize = 1024;
/// Memory read at a time.
const CHUNK: u64 = 1 << 20;
const PAGE: u64 = 0x1000;
/// Places this close to each other are read together.
const NEAR: u32 = 1024;

/// What the places must have done since the last look.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keep {
    Same,
    Changed,
    Less,
    More,
}

#[derive(Clone)]
pub enum Seek {
    Bytes(Pattern),
    /// As typed: looked for as an integer, a float and a double.
    Number(String),
}

/// How the bytes of a place are read, as in `Left::form`.
pub mod form {
    /// As many as were searched for. Up to 8 of them are a number.
    pub const BYTES: u8 = 0;
    pub const INT: u8 = 1;
    /// 32 bits as well, for what is too large for a sign.
    pub const UNSIGNED: u8 = 2;
    pub const LONG: u8 = 3;
    pub const FLOAT: u8 = 4;
    pub const DOUBLE: u8 = 5;
    pub const SHORT: u8 = 6;
    /// 16 bits, too large for a sign.
    pub const WORD: u8 = 7;

    /// `None` for bytes, which have the length of what was searched for.
    pub fn size(form: u8) -> Option<u64> {
        match form {
            INT | UNSIGNED | FLOAT => Some(4),
            LONG | DOUBLE => Some(8),
            SHORT | WORD => Some(2),
            _ => None,
        }
    }

    pub fn name(form: u8) -> &'static str {
        ["", "integer", "integer", "integer, 8 bytes", "float", "double", "integer, 2 bytes", "integer, 2 bytes"].get(form as usize).copied().unwrap_or_default()
    }

    pub fn text(form: u8, value: u64) -> String {
        // Seven digits are all a float is sure of, and nobody reads more of a double.
        let short = |v: f64, digits: usize| {
            let v = format!("{v:.*}", digits.saturating_sub(1 + v.abs().max(1.0).log10() as usize));
            if v.contains('.') { v.trim_end_matches('0').trim_end_matches('.').into() } else { v }
        };
        match form {
            INT => (value as i32).to_string(),
            LONG => (value as i64).to_string(),
            SHORT => (value as i16).to_string(),
            FLOAT if plain(f32::from_bits(value as u32) as f64) => short(f32::from_bits(value as u32) as f64, 7),
            FLOAT => format!("{:e}", f32::from_bits(value as u32)),
            DOUBLE if plain(f64::from_bits(value)) => short(f64::from_bits(value), 9),
            DOUBLE => format!("{:e}", f64::from_bits(value)),
            _ => value.to_string(),
        }
    }

    /// Whether anybody would write it without an exponent.
    pub(super) fn plain(v: f64) -> bool {
        v == 0.0 || (1e-4..1e9).contains(&v.abs())
    }
}

/// A place that is still in question.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Left {
    pub va: u64,
    /// Which reading of the number fits here, one of `form`.
    pub form: u8,
    /// As it was at the last look. For more than 8 bytes a number that differs when they do.
    pub value: u64,
}

/// The distance from the start of its part and the form in the lowest three bits, then the value.
#[derive(Clone, Copy)]
struct Hit(u32, [u32; 2]);

impl Hit {
    fn new(at: u32, form: u8, value: u64) -> Self {
        Self(at << 3 | form as u32, [value as u32, (value >> 32) as u32])
    }
    fn at(self) -> u32 {
        self.0 >> 3
    }
    fn form(self) -> u8 {
        self.0 as u8 & 7
    }
    fn value(self) -> u64 {
        self.1[0] as u64 | (self.1[1] as u64) << 32
    }
}

#[derive(Default)]
struct Part {
    start: u64,
    /// How many are in the parts before.
    before: usize,
    hits: Vec<Hit>,
}

#[derive(Default)]
pub struct Narrow {
    parts: Vec<Part>,
    len: usize,
    /// How long bytes are that were searched for.
    long: u64,
    cut: bool,
    rounds: usize,
}

impl Narrow {
    /// Every place in readable memory that has these bytes, or in writable memory this number.
    pub fn start(q: &Seek, regions: &[Region], m: SharedMemory, t: &Token) -> Narrow {
        Self::search(q, regions, &*m, t, MANY)
    }

    fn search(q: &Seek, regions: &[Region], m: &dyn Memory, t: &Token, many: usize) -> Narrow {
        let number = match q {
            Seek::Number(s) => match Number::parse(s) {
                Ok(n) => Some(n),
                Err(_) => return Narrow::default(),
            },
            Seek::Bytes(Pattern::Number(n)) => Some(*n),
            Seek::Bytes(_) => None,
        };
        let long = match q {
            Seek::Bytes(Pattern::Bytes(p)) if !p.is_empty() => p.len() as u64,
            _ if number.is_some() => 8,
            _ => return Narrow::default(),
        };
        // What lies side by side may hold a value across the border.
        let mut all: Vec<Range<u64>> = vec![];
        for r in regions.iter().filter(|r| r.read && !r.guard && (r.write || number.is_none())) {
            match all.last_mut() {
                Some(l) if l.end == r.range.start => l.end = r.range.end,
                _ => all.push(r.range.clone()),
            }
        }
        t.set_total(all.iter().map(|r| r.end - r.start).sum());
        let chunks: Vec<Range<u64>> = all.iter().flat_map(|r| r.clone().step_by(CHUNK as usize).map(|at| at..r.end.min(at + CHUNK + long - 1))).collect();
        // `more` hears of the places now and then, and says whether to go on.
        let look = |r: &Range<u64>, more: &dyn Fn(usize) -> bool| {
            let mut hits = vec![];
            let mut add = |at: u64, form: u8, b: &[u8]| {
                // The rest is there for what begins in this chunk.
                if at >= CHUNK {
                    return false;
                }
                hits.push(Hit::new(at as u32, form, value(b)));
                hits.len() % SOME != 0 || more(SOME)
            };
            pieces(m, r.clone(), |va, bytes| {
                let from = va - r.start;
                let mut on = true;
                match (&number, q) {
                    // Zeros are everywhere, and only of interest where a number can be expected.
                    (Some(n), _) => n.find(bytes, if n.is_zero() { 4 } else { 1 }, |i, form| {
                        on = add(from + i as u64, form, &bytes[i..][..form::size(form).unwrap_or(8) as usize]);
                        on
                    }),
                    (None, Seek::Bytes(Pattern::Bytes(p))) => find_overlapping(p, bytes, |i, n| {
                        on = add(from + i as u64, form::BYTES, &bytes[i..i + n]);
                        on
                    }),
                    _ => {}
                }
                on
            });
            t.advance(CHUNK);
            Part { start: r.start, before: 0, hits }
        };
        let found = AtomicUsize::new(0);
        let count = |n: usize| found.fetch_add(n, Relaxed) + n < many;
        let work = |r: &Range<u64>| {
            if t.cancelled() || !count(0) {
                return Part::default();
            }
            let mut p = look(r, &count);
            p.hits.shrink_to_fit();
            count(p.hits.len() % SOME);
            p
        };
        let mut parts: Vec<Part> = chunks.par_iter().map(work).collect();
        let cut = !count(0);
        if cut {
            // Too many to follow. These have gaps, so look for the first ones in their order.
            parts.clear();
            let mut left = MATCH_LIMIT.min(many);
            for r in chunks.iter().take_while(|_| !t.cancelled()) {
                let mut p = look(r, &|_| true);
                p.hits.truncate(left);
                left -= p.hits.len();
                parts.push(p);
                if left == 0 {
                    break;
                }
            }
        }
        Self { long, cut, ..Default::default() }.with(parts)
    }

    /// These places, which are sorted, whatever they hold now, `long` bytes each.
    pub fn these(places: &[u64], long: u64, m: SharedMemory) -> Narrow {
        let part = |near: &[u64]| {
            let hit = |va: &u64| Hit::new((va - near[0]) as u32, form::BYTES, now(&*m, *va, long).unwrap_or(0));
            Part { start: near[0], before: 0, hits: near.iter().map(hit).collect() }
        };
        let parts = places.chunk_by(|a, b| a / CHUNK == b / CHUNK).map(part).collect();
        Self { long, ..Default::default() }.with(parts)
    }

    fn with(mut self, mut parts: Vec<Part>) -> Self {
        parts.retain(|p| !p.hits.is_empty());
        self.len = 0;
        for p in &mut parts {
            p.before = self.len;
            self.len += p.hits.len();
        }
        self.parts = parts;
        self
    }

    /// Places that cannot be read right now stay.
    pub fn keep(&self, k: Keep, m: SharedMemory, t: &Token) -> Narrow {
        t.set_total(self.len as u64);
        let work = |p: &Part| {
            if t.cancelled() {
                return Part::default();
            }
            t.advance(p.hits.len() as u64);
            Part { start: p.start, before: 0, hits: still(p.start, &p.hits, self.long, k, &*m) }
        };
        let parts = self.parts.par_iter().map(work).collect();
        Self { long: self.long, cut: self.cut, rounds: self.rounds + 1, ..Default::default() }.with(parts)
    }

    /// Whether places were left out because of what they did.
    pub fn narrowed(&self) -> bool {
        self.rounds > 0
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// There were more than can be followed. These are the first of them.
    pub fn cut(&self) -> bool {
        self.cut
    }
    /// How many bytes a place has.
    pub fn size(&self, l: &Left) -> u64 {
        form::size(l.form).unwrap_or(self.long)
    }

    /// In order of their addresses.
    pub fn get(&self, r: Range<usize>) -> Vec<Left> {
        let from = self.parts.partition_point(|p| p.before + p.hits.len() <= r.start);
        let skip = self.parts.get(from).map_or(0, |p| r.start - p.before);
        let all = self.parts[from..].iter().flat_map(|p| p.hits.iter().map(|h| Left { va: p.start + h.at() as u64, form: h.form(), value: h.value() }));
        all.skip(skip).take(r.len()).collect()
    }
}

/// What a place holds. More than 8 bytes are too many to keep, so they are only told apart.
fn value(b: &[u8]) -> u64 {
    let mut v = [0; 8];
    if b.len() > 8 {
        return std::hash::BuildHasher::hash_one(&std::hash::BuildHasherDefault::<std::hash::DefaultHasher>::default(), b);
    }
    v[..b.len()].copy_from_slice(b);
    u64::from_le_bytes(v)
}

/// What a place holds now.
pub fn now(m: &dyn Memory, va: u64, size: u64) -> Option<u64> {
    let mut b = vec![0; size as usize];
    (m.read(va, &mut b) == b.len()).then(|| value(&b))
}

/// Read a range until `f` has enough, and go on behind pages that cannot be read.
fn pieces(m: &dyn Memory, r: Range<u64>, mut f: impl FnMut(u64, &[u8]) -> bool) {
    let mut b = vec![0; (r.end - r.start) as usize];
    let mut at = r.start;
    while at < r.end {
        let n = m.read(at, &mut b[..(r.end - at) as usize]) as u64;
        if n > 0 && !f(at, &b[..n as usize]) {
            return;
        }
        at = ((at + n) / PAGE + 1) * PAGE;
    }
}

fn still(start: u64, hits: &[Hit], long: u64, k: Keep, m: &dyn Memory) -> Vec<Hit> {
    let mut out: Vec<Hit> = vec![];
    let mut b = vec![];
    for near in hits.chunk_by(|a, b| b.at() - a.at() < NEAR) {
        let (first, last) = (near[0].at(), near[near.len() - 1].at());
        b.resize((last - first) as usize + long.max(8) as usize, 0);
        let n = m.read(start + first as u64, &mut b);
        let read = |at: u32, size: u64| {
            let i = (at - first) as usize;
            if i + size as usize <= n { Some(value(&b[i..i + size as usize])) } else { now(m, start + at as u64, size) }
        };
        for (i, h) in near.iter().enumerate() {
            let size = form::size(h.form()).unwrap_or(long);
            let Some(new) = read(h.at(), size) else {
                out.push(*h);
                continue;
            };
            // What stands before the upper half of a double, if this can be one.
            let low = i.checked_sub(1).map(|i| near[i]).filter(|l| l.at() + 4 == h.at() && (start + h.at() as u64) % 8 == 4);
            if let Some(l) = low.filter(|l| open(l, h, new))
                && let Some(double) = read(l.at(), 8)
            {
                let is = halves(double);
                if is != Is::Either {
                    // Settled, so what was kept for the other case goes.
                    let wrong = |o: &Hit| o.at() == l.at() && (is == Is::Double || o.form() == form::DOUBLE);
                    while out.last().is_some_and(wrong) {
                        out.pop();
                    }
                }
                let known = is == Is::Either && l.form() == form::DOUBLE;
                if is != Is::Apart && !known && fits(k, form::DOUBLE, l.value(), double, 8) {
                    out.push(Hit::new(l.at(), form::DOUBLE, double));
                }
                if is == Is::Double {
                    continue;
                }
            }
            let form = settled(h.form(), h.value(), new);
            if fits(k, form, h.value(), new, size) {
                out.push(Hit::new(h.at(), form, new));
            }
        }
    }
    out
}

/// Zero looks the same in every form. What it turns into tells which one it was.
fn settled(form: u8, old: u64, new: u64) -> u8 {
    if form == form::INT && old == 0 && new != 0 && real(new as u32) { form::FLOAT } else { form }
}

/// Whether these bits are a float that anybody would write.
fn real(v: u32) -> bool {
    v >> 24 != 0 && v >> 24 != 0xFF && form::plain(f32::from_bits(v) as f64)
}

fn fits(k: Keep, form: u8, old: u64, new: u64, size: u64) -> bool {
    let sign = |v: u64| ((v << (64 - size * 8)) as i64) >> (64 - size * 8);
    let than = match (k, form) {
        (Keep::Same, _) => return new == old,
        (Keep::Changed, _) => return new != old,
        (_, form::INT) => (new as i32).partial_cmp(&(old as i32)),
        (_, form::LONG) => (new as i64).partial_cmp(&(old as i64)),
        (_, form::FLOAT) => f32::from_bits(new as u32).partial_cmp(&f32::from_bits(old as u32)),
        (_, form::DOUBLE) => f64::from_bits(new).partial_cmp(&f64::from_bits(old)),
        (_, form::UNSIGNED) => new.partial_cmp(&old),
        _ if size > 8 => None,
        // Nobody knows whether it has a sign, so it stays if either reading did that.
        _ if new.cmp(&old) == sign(new).cmp(&sign(old)) => new.partial_cmp(&old),
        _ => return true,
    };
    than.is_some_and(|o| if k == Keep::Less { o.is_lt() } else { o.is_gt() })
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Is {
    Double,
    /// Two values beside each other.
    Apart,
    Either,
}

/// Whether two places beside each other may still be one double: both were zero, or both readings
/// have been kept since.
fn open(low: &Hit, high: &Hit, new: u64) -> bool {
    let zero = |h: &Hit| h.form() == form::INT && h.value() == 0;
    zero(low) && zero(high) && new != 0 || low.form() == form::DOUBLE && high.form() == form::FLOAT
}

/// What 8 bytes are that were zero, judged by which reading a person would sooner write.
fn halves(double: u64) -> Is {
    let (low, high, v) = (double as u32, (double >> 32) as u32, f64::from_bits(double));
    let digits = |s: String| s.trim_start_matches(['-', '0', '.']).bytes().filter(u8::is_ascii_digit).count();
    let float = |v: u32| digits(f32::from_bits(v).to_string());
    match (low as i32).unsigned_abs() {
        _ if double == 0 => Is::Either,
        _ if !form::plain(v) => Is::Apart,
        // One number, and 3.390625 beside a zero is sooner a hundred.
        0 => match float(high) as i32 - digits(v.to_string()) as i32 {
            3.. => Is::Double,
            ..-2 => Is::Apart,
            _ => Is::Either,
        },
        n if n < 1 << 16 || real(low) && float(low) <= 6 => Is::Apart,
        n if n < 1 << 27 || real(low) => Is::Either,
        _ => Is::Double,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        core::search::Mode,
        dbg::RegionKind,
    };
    use std::sync::{Arc, Mutex};

    const BASE: u64 = 0x10_0000;

    /// Some memory, of which one page can go away.
    struct Fake(Mutex<Vec<u8>>, Mutex<Option<u64>>);
    impl Fake {
        fn new(len: usize) -> Arc<Self> {
            Arc::new(Self(Mutex::new(vec![0xEE; len]), Mutex::default()))
        }
        fn put(&self, at: usize, b: &[u8]) {
            self.0.lock().unwrap()[at..at + b.len()].copy_from_slice(b);
        }
    }
    impl Memory for Fake {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            let b = self.0.lock().unwrap();
            let gone = self.1.lock().unwrap().map_or(u64::MAX, |p| BASE + p * PAGE);
            if va >= gone && va < gone + PAGE {
                return 0;
            }
            let end = if va < gone { gone.min(BASE + b.len() as u64) } else { BASE + b.len() as u64 };
            let n = out.len().min(end.saturating_sub(va) as usize);
            let at = (va - BASE) as usize;
            out[..n].copy_from_slice(&b[at..at + n]);
            n
        }
    }

    fn region(range: Range<u64>, write: bool) -> Region {
        Region { range, kind: RegionKind::Private, read: true, write, exec: false, guard: false }
    }
    fn whole(m: &Fake) -> [Region; 1] {
        [region(BASE..BASE + m.0.lock().unwrap().len() as u64, true)]
    }
    fn places(n: &Narrow) -> Vec<(u64, u8)> {
        n.get(0..n.len()).iter().map(|l| (l.va - BASE, l.form)).collect()
    }

    #[test]
    fn a_number_is_found_in_every_form_and_followed() {
        let m = Fake::new(3 << 20);
        let t = Token::default();
        m.put(0x101, &100i32.to_le_bytes());
        m.put(0x200, &100f32.to_le_bytes());
        m.put(0x300, &99.7f32.to_le_bytes());
        m.put(0x400, &100f64.to_le_bytes());
        // Across the border of two chunks.
        m.put((1 << 20) - 2, &100i32.to_le_bytes());
        m.put((2 << 20) - 5, &100f64.to_le_bytes());
        let n = Narrow::start(&Seek::Number("100".into()), &whole(&m), m.clone(), &t);
        let all = [(0x101, form::INT), (0x200, form::FLOAT), (0x300, form::FLOAT), (0x400, form::DOUBLE), ((1 << 20) - 2, form::INT), ((2 << 20) - 5, form::DOUBLE)];
        assert_eq!(places(&n), all);
        assert_eq!(n.get(2..4).iter().map(|l| l.va - BASE).collect::<Vec<_>>(), [0x300, 0x400]);

        m.put(0x101, &(-5i32).to_le_bytes());
        m.put(0x200, &(-1f32).to_le_bytes());
        m.put(0x400, &100.5f64.to_le_bytes());
        let n = n.keep(Keep::Less, m.clone(), &t);
        assert_eq!(places(&n), all[..2]);
        // Compared with the last look, not with the first.
        m.put(0x101, &7i32.to_le_bytes());
        m.put(0x200, &(-2f32).to_le_bytes());
        let n = n.keep(Keep::More, m.clone(), &t);
        assert_eq!(places(&n), all[..1]);
        assert_eq!(n.get(0..9), [Left { va: BASE + 0x101, form: form::INT, value: 7 }]);
        assert_eq!(n.keep(Keep::Same, m.clone(), &t).keep(Keep::Changed, m, &t).len(), 0);
    }

    #[test]
    fn what_cannot_be_read_stays() {
        let m = Fake::new(4 * PAGE as usize);
        let t = Token::default();
        for at in [0x10, 0x1010, 0x1FFE, 0x2010] {
            m.put(at, &1234i32.to_le_bytes());
        }
        let n = Narrow::start(&Seek::Number("1234".into()), &whole(&m), m.clone(), &t);
        assert_eq!(n.len(), 4);
        *m.1.lock().unwrap() = Some(1);
        for at in [0x10, 0x2010] {
            m.put(at, &1i32.to_le_bytes());
        }
        let n = n.keep(Keep::Changed, m.clone(), &t);
        assert_eq!(places(&n).iter().map(|p| p.0).collect::<Vec<_>>(), [0x10, 0x1010, 0x1FFE, 0x2010]);
        // It comes back with the value it had.
        *m.1.lock().unwrap() = None;
        assert_eq!(n.keep(Keep::Changed, m.clone(), &t).len(), 0);
        // A search goes on behind it as well.
        *m.1.lock().unwrap() = Some(1);
        m.put(0x2010, &1234i32.to_le_bytes());
        assert_eq!(places(&Narrow::start(&Seek::Number("1234".into()), &whole(&m), m.clone(), &t)), [(0x2010, form::INT)]);
    }

    #[test]
    fn numbers_are_looked_for_where_they_can_change_and_bytes_everywhere() {
        let m = Fake::new(4 * PAGE as usize);
        let t = Token::default();
        m.put(0x20, b"secret-key-bytes");
        m.put(0x1020, b"secret-key-bytes");
        let regions = [region(BASE..BASE + PAGE, false), region(BASE + PAGE..BASE + 4 * PAGE, true)];
        let q = Seek::Bytes(Pattern::parse(Mode::Text, "secret-key-bytes", false).unwrap());
        let n = Narrow::start(&q, &regions, m.clone(), &t);
        assert_eq!(places(&n), [(0x20, form::BYTES), (0x1020, form::BYTES)]);
        assert_eq!(n.size(&n.get(0..1)[0]), 16);
        m.put(0x102F, b"!");
        let n = n.keep(Keep::Changed, m.clone(), &t);
        assert_eq!(places(&n), [(0x1020, form::BYTES)]);
        let word = u32::from_le_bytes(*b"secr").to_string();
        assert_eq!(places(&Narrow::start(&Seek::Number(word), &regions, m, &t)), [(0x1020, form::INT)]);
    }

    /// Zero is searched for where numbers are, and what comes out of it says what it was.
    #[test]
    fn zeros_show_their_form_later() {
        let m = Fake::new(PAGE as usize);
        let t = Token::default();
        m.put(0x40, &[0; 9]);
        let n = Narrow::start(&Seek::Number("0".into()), &whole(&m), m.clone(), &t);
        assert_eq!(places(&n), [(0x40, form::INT), (0x44, form::INT)]);
        m.put(0x40, &25.5f32.to_le_bytes());
        m.put(0x44, &25i32.to_le_bytes());
        let n = n.keep(Keep::More, m, &t);
        assert_eq!(places(&n), [(0x40, form::FLOAT), (0x44, form::INT)]);
        assert_eq!(n.get(0..2).iter().map(|l| form::text(l.form, l.value)).collect::<Vec<_>>(), ["25.5", "25"]);
    }

    /// The size of what is searched for is not known, nor whether it has a sign.
    #[test]
    fn whole_numbers_are_followed_with_their_sign_and_size() {
        let t = Token::default();
        let plain = |s: &str| Pattern::Number(Number::integer(s).unwrap());
        let typed = |s: &str| Pattern::parse(Mode::Value, s, false).unwrap();
        for (from, to, keep) in [(100, -5, Keep::Less), (60000, 70000, Keep::More), (-5, 10, Keep::More), (300, 299, Keep::Less), (100, 101, Keep::More)] {
            for q in [plain(&from.to_string()), typed(&from.to_string())] {
                let m = Fake::new(PAGE as usize);
                m.put(0x40, &i32::to_le_bytes(from));
                let n = Narrow::start(&Seek::Bytes(q), &whole(&m), m.clone(), &t);
                assert_eq!(n.len(), 1);
                m.put(0x40, &i32::to_le_bytes(to));
                assert_eq!(n.keep(keep, m.clone(), &t).len(), 1, "{from} to {to}");
            }
        }
        // In 16 bits, with other values around it.
        let m = Fake::new(PAGE as usize);
        m.put(0x81, &60000u16.to_le_bytes());
        m.put(0x91, &(-5i16).to_le_bytes());
        let n = Narrow::start(&Seek::Bytes(plain("60000")), &whole(&m), m.clone(), &t);
        assert_eq!(places(&n), [(0x81, form::WORD)]);
        m.put(0x81, &59000u16.to_le_bytes());
        assert_eq!(n.keep(Keep::Less, m.clone(), &t).len(), 1);
        let n = Narrow::start(&Seek::Bytes(plain("-5")), &whole(&m), m.clone(), &t);
        assert_eq!(form::text(n.get(0..1)[0].form, n.get(0..1)[0].value), "-5");
        m.put(0x91, &7i16.to_le_bytes());
        assert_eq!(n.keep(Keep::More, m.clone(), &t).len(), 1);
    }

    /// A double is found as two zeros, and nothing says which of them it was until it is another number.
    #[test]
    fn a_double_that_was_zero_is_followed_where_it_begins() {
        let t = Token::default();
        let zero = |m: &Arc<Fake>| Narrow::start(&Seek::Number("0".into()), &whole(m), m.clone(), &t);
        let shown = |n: &Narrow| n.get(0..n.len()).iter().map(|l| (l.va - BASE, form::name(l.form), form::text(l.form, l.value))).collect::<Vec<_>>();
        for v in [100.0, 101.1, 1.0, -3.0, 1.0 / 3.0, 12.75, 1e6] {
            let m = Fake::new(PAGE as usize);
            m.put(0x40, &[0; 8]);
            m.put(0x40, &f64::to_le_bytes(0.0));
            let n = zero(&m);
            m.put(0x40, &f64::to_le_bytes(v));
            let n = n.keep(Keep::Changed, m.clone(), &t);
            let all = shown(&n);
            assert!(all.contains(&(0x40, "double", form::text(form::DOUBLE, v.to_bits()))), "{v}: {all:?}");
            m.put(0x40, &f64::to_le_bytes(100.5));
            let n = n.keep(if v < 100.5 { Keep::More } else { Keep::Less }, m.clone(), &t);
            assert_eq!(shown(&n), [(0x40, "double", "100.5".into())], "{v}");
        }
        // Floats, alone or side by side, are not joined.
        for (a, b) in [(0.0, 1.0), (0.0, 100.0), (0.0, 0.5), (25.5, 3.0), (0.0, 37.4159), (0.0, 0.123456)] {
            let m = Fake::new(PAGE as usize);
            m.put(0x40, &[0; 8]);
            let n = zero(&m);
            m.put(0x40, &f32::to_le_bytes(a));
            m.put(0x44, &f32::to_le_bytes(b));
            let n = n.keep(Keep::More, m.clone(), &t);
            assert!(n.get(0..9).iter().all(|l| l.form == form::FLOAT) && n.len() == (a != 0.0) as usize + 1, "{a} {b}: {:?}", shown(&n));
        }
        // What could be either is followed as both until a value tells.
        let m = Fake::new(PAGE as usize);
        m.put(0x40, &[0; 8]);
        let n = zero(&m);
        m.put(0x44, &2.5f32.to_le_bytes());
        let n = n.keep(Keep::More, m.clone(), &t);
        assert_eq!(shown(&n), [(0x40, "double", "8".into()), (0x44, "float", "2.5".into())]);
        m.put(0x44, &100f32.to_le_bytes());
        assert_eq!(shown(&n.keep(Keep::More, m.clone(), &t)), [(0x44, "float", "100".into())]);
        m.put(0x40, &1000f64.to_le_bytes());
        assert_eq!(shown(&n.keep(Keep::More, m, &t)), [(0x40, "double", "1000".into())]);
    }

    #[test]
    fn of_what_is_everywhere_only_the_first_are_kept() {
        let m = Fake::new(8 << 20);
        let t = Token::default();
        m.put(0, &vec![0; 8 << 20]);
        let start = |many| Narrow::search(&Seek::Number("0".into()), &whole(&m), &*m, &t, many);
        assert!(!start((2 << 20) + 1).cut());
        let n = start(300_000);
        assert!(n.cut());
        assert_eq!((n.len(), n.get(299_999..n.len())[0].va), (300_000, BASE + 299_999 * 4));
    }

    #[test]
    fn values_read_as_a_person_writes_them() {
        let f = |v: f32| form::text(form::FLOAT, v.to_bits() as u64);
        assert_eq!([f(100.0), f(99.7), f(0.1), f(-1.5), f(1234567.0), f(0.0)], ["100", "99.7", "0.1", "-1.5", "1234567", "0"]);
        assert_eq!(f(1e-20), "1e-20");
        assert_eq!(form::text(form::INT, (-3i32) as u32 as u64), "-3");
        assert_eq!(form::text(form::UNSIGNED, 3_000_000_000), "3000000000");
        assert_eq!(form::text(form::DOUBLE, 2.25f64.to_bits()), "2.25");
    }
}
