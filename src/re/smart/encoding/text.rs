//! How much a byte sequence looks like the text found in programs.
//!
//! A bigram model over 32 character classes gives the cost of each byte in quarter
//! bits. Eight bits is what random data costs, so `8 - cost` is evidence for text and
//! sums are log-odds: a total gain of 40 bits happens by chance once in 2^40.
use std::{ops::Range, sync::OnceLock};

/// Cost of class `col` after class `row` in quarter bits, offset by '0'. Classes are
/// a-z, digit, space, `._-\/:`, other punctuation, NUL and newlines, anything else (whose
/// row holds the unconditional costs). Counted over 9 MB of strings from Windows binaries.
const BIGRAMS: &[u8; 1024] = b"\
    PD?AQOA[B[P=B>[A[?@:EFUOIVIGIML[<EED=JPT@CR;OMALYDFJ?RGUE[>JCJG[=LDL<NW?F[ABKP:FU?G=DTRQH[GLELL[?JHE:JQN>XQBIN?GZEEKGLMMM[D<@D@[\
    BM@?IIIRK[PDC>OHL;>?NFLDK[K?BJC[<NJL?CPS9[[CQR;I[AF?EPLQI[CCFNM[DNHI7KHG?[RGKDEIW@>ICRRYS[M>AID[:RIL7OSQ>YNNLL?KWBGBHPNSJULAEMB[\
    EI>ADEFXT[X?D8=GYF>?YEYQ[GTQJTQ[GMKN5JMMKNEQMP;COLBLDLMMO[ANBKH[?HFI7KEJ@WSJGDMFSIAEFNMVD[K??HA[>KKE9OOU;[X=LQ=H[MDDCSQTH[JDBHD[\
    ;CJI9LKT=[SHEM>>YK@KETRSV[MDAMI[@PA=?E=OCYJKMGAI[I@;GHT[R[Q@BHE[IHBDOBHYI[KBA9GC[;CA@GANV[[CJUN[=OEF<OPGC[J?IM>>U<D@DKSTN[NGBMD[\
    QPMLPLOOOPOFJPOKOGNM2OMPO[CJEKG[?OEF8KJV?[JLFH<JYCCAGFRWC[QABHE[EREM:KPD@[HMKQBDWJ@:EQMYDVR?>FB[>QGJ:LQ?;[WJMO?GZ@DCEPKTE[P@AHD[\
    DFFE?HIWA[[?A<U?[;<<XT[P[[SKLIN[:PEL7NTT8YYPITCFYOIMWQQYY[EOD?P[=OLJ>MSE8ZSMFA@JUC;PISHQW[JFEJE[EL@L@MIQAWVPDSP?TMG9TLLPCT>C@=?[\
    HCFIEKNNFYQJF@D=VJ;FMNKYYRL;<E?[<SKP3RPTFWYRSRAMZPMNAPEWTQMOJFG[ECEBFERQUUSURR[PTRQQRSKEU[5E:@A[?D@BD@KH@TOFDCBBRC?=FHDWPZING>L[\
    CG>AEEFHCTNFCFHBSD@EHICKXW>@>AC[AJFEJMNMIWVEKGQIYLAEGGFHXU<<C8>[BF>ABADHAOLGACEBRB=AFICOVTHLAB[[@IBC=GGH@WLCFAADU@A?FIJMJUDBBEE[";

/// Bitmap of the 2048 most common letter trigrams in the same strings, six to a character.
/// They make up 91% of real trigrams and 12% of random ones.
const TRIGRAMS: &[u8; 2930] = b"\
    <000DAB00U5T@MT=;10040<0P0A521000000XX000000100@OIkEBT<1dEHL40000E6X30000`GUh@@F43EKBL02Y`0E400000000100@P41000@03Xh1000@X000@0000dUP0000000\
    000000000J80400000000A@@00000000040@B2000000004A@00501@00200F0<00000@0000000000P00000H0^N04000@2450100@_ij004010000@55[0aP;20000@D1@1A445P@P\
    0000P08Q_<0@R200001A442AIP8D59I100Q30000000000000@040000004PX64000@08;0I4P0l2n^24110@000D000@KPi000000000049101400000405`8454T00000@4110@002\
    48@0058J010004@000@000002000000Clj310454ICN`o9k3<0ZX4C@6@4190A040P0<X00000@000UAb4`51C0m5T?82P@@48Y00004lOnnE]5cAoW_O5AP4@41301440DAP8P40@40\
    000@@6D0000000000000@10h0@T01000000000LQRP00000000014400000000000PR4000400000A0400102040040P2001000000000000@000000044120000000100400dBl>001\
    00@0P0000800Pa00000000004110@0004A@000PX000P00000@4110@1820800@0A8000000000000000000000002Yh2000000`000000=PS10000000000000`4ZT0000000000000\
    000000000P0JN10080000001@004000000200880000000000000000B0000084:<04981AFT3UA2<02XH6`4405M8B000000020000004000IT475AT@`oej3<0[5D1R\\00001A0=3D\
    IeN@]Ia@00004A0000000@0000000@400000000000000000000@008000000000000000000000000000000000000000P010000000000000000040000000000000000000000000\
    0000000@000000000@40000080R21000000H01000P0X00000000000000@0000024000000008000000100010P0004000P00000000000000P00000000H4\\ND080000404A00`Oik\
    >000001@000000o1;;200000000G4=51100@000071VG410200000@000DA08@T1H0H1Q30100@00000000000000000<eZSQAH000810@000d0n>1110000P000000Ch`P000001000\
    0000A4440000P3PX3ATT6000004000@542010000i`0000000000000000000000PAhZ300404IBNd59k5MQRc4@B0@?Ij1A003`2<<80000@4:10@@0D4010@440P1XNA0891000001\
    @8@]9S1mW]?0@V4@411000000000000000000P00:@02@0ED460A@@00P@8Q4020DH200000<020000004001IT4=LAd4`oik70`03DAR>40000MEYO1A@<@T1A08QZ30A0004Q@1000\
    0100000000>UZ70000@00I0C400d1:62010000P04@@043XJ00000@500@411AA040000000YK4ETUY000004110@2124A@FT00`0000000000000000000000000000000000000000\
    0000000000000000000000000000000000000000000000000000000000000000000004A000000000000000000000000hD^>50000AR404APVaOin?1T4001@D00000o1?;200004\
    1@014404A@4@4110^a_oE0@200000A4444I@8@UYkA4P:14A00001000000d@P<00000VQ;;4000@T890C400d5^?249;1@0P04A@@PC`aR00000H0<@01101400400009X:1ATT1000\
    005@P2mT<GdIfF`1HJ040004@@00000000310000`Cij1004448bB@4110og_o0@@206000A4W5l3n\\00000@0004A@4D4010A040L6mN@0@I100004A@@4U1SAA6\\050X6@41001440\
    0000@0020000004R800:@042020CP000Ph3P0000L0000000<PR3000000000IP0281X0@7]h00000P4R<00000GTR1<IP80W1c0000000000000000000000000004TR2000000010@\
    000d2Z600000000000000GPi000000000000000000000000=000@200000000000000000000000000000000000000000000009j@0000000000000:@P0000000000@400P0>8800\
    000000000000100`P0000020000000004@2006@000000P@0000000000@0000000000000004000000@R0000000100000000@000000000130000000000000002000000000041B0\
    00000000000000408100000000000000000000000000400000@00P810@0000082200000000000002P000000000000010A040D00000001A0P2000004000@40201000000000000\
    0@00000000000000000P0000000000000080P000000000000000000000000000000000000000000000000000000000000000000000200000000000000000000000";

/// Quarter bits for an upper and a lower case letter after two bytes, which are each NUL or
/// control, space, digit, lower case, other or upper case. Counted over 128,000 strings from
/// Windows and MSYS binaries.
const CASE: [[(i32, i32); 6]; 6] = [
    [(2, 8), (4, 4), (4, 4), (18, 0), (4, 4), (8, 2)],
    [(2, 8), (2, 6), (20, 0), (28, 0), (12, 1), (7, 2)],
    [(2, 8), (5, 3), (4, 4), (24, 0), (2, 6), (6, 3)],
    [(2, 8), (10, 1), (7, 2), (13, 1), (4, 4), (19, 0)],
    [(2, 8), (4, 4), (4, 4), (26, 0), (3, 6), (6, 3)],
    [(2, 8), (6, 3), (0, 21), (20, 0), (1, 12), (1, 12)],
];

/// Quarter bits per byte of random data.
const FLAT: i32 = 32;
/// Give up extending once the evidence has dropped this far below its peak.
const DROP: i32 = 14 * 4;

fn class(c: u8) -> usize {
    match c {
        b'a'..=b'z' => (c - b'a') as usize,
        b'A'..=b'Z' => (c - b'A') as usize,
        b'0'..=b'9' => 26,
        b' ' => 27,
        b'.' | b'_' | b'-' | b'\\' | b'/' | b':' => 28,
        0x21..=0x7E => 29,
        0 | b'\t' | b'\r' | b'\n' => 30,
        _ => 31,
    }
}

/// Quarter bits for which member of its class `c` is: letter case, digit value and so on.
fn member(p: u8, c: u8) -> i32 {
    match class(c) {
        0..26 if p.is_ascii_alphabetic() => match (p.is_ascii_uppercase(), c.is_ascii_uppercase()) {
            (false, true) => 13,
            (true, false) => 6,
            _ => 1,
        },
        0..26 => 4,
        26 => 13,
        27 => 0,
        28 => 10,
        29 => 17,
        30 => 6,
        _ => 29,
    }
}

/// Row and column of `CASE`.
fn kind(c: u8) -> usize {
    match c {
        0..0x20 => 0,
        b' ' => 1,
        b'0'..=b'9' => 2,
        b'a'..=b'z' => 3,
        b'A'..=b'Z' => 5,
        _ => 4,
    }
}

/// Choose between each byte of an XOR key and the same byte with bit 5 flipped, which turns
/// letters into the other case and words stay words. How cases follow each other settles it,
/// for all key bytes at once: one flipped alone often looks worse than none. Returns the
/// chance that every choice is right.
pub fn cases(b: &[u8], key: &mut [u8]) -> f32 {
    const FLIP: [u8; 2] = [0, 0x20];
    let (m, p) = (model(), key.len());
    if p < 2 || b.len() < p {
        return 1.0;
    }
    // Cost at each position of the key, by the choices there, one before and two before.
    let mut costs = vec![[[[0i32; 2]; 2]; 2]; p];
    let (mut last, mut prev) = (0, 0);
    for (i, &c) in b.iter().enumerate() {
        let c = c ^ key[i % p];
        let t = &mut costs[i % p];
        for (x, y, z) in (0..8).map(|n| (n >> 2, n >> 1 & 1, n & 1)) {
            // Nothing precedes the first two bytes, whatever the key.
            let last = if i < 2 { 0 } else { last ^ FLIP[x] };
            let prev = if i < 1 { 0 } else { prev ^ FLIP[y] };
            t[x][y][z] += m.cased(last, prev, c ^ FLIP[z]);
        }
        (last, prev) = (prev, c);
    }
    let total = |s: &[usize]| -> i32 { (0..p).map(|j| costs[j][s[(j + p - 2) % p]][s[(j + p - 1) % p]][s[j]]).sum() };
    // The cheapest way round the key for each choice of its first two bytes.
    let mut best: Option<(i32, Vec<usize>)> = None;
    for first in 0..4 {
        let begin = [first >> 1, first & 1];
        let mut reach = [[None; 2]; 2];
        reach[begin[0]][begin[1]] = Some(0);
        let mut from: Vec<[[usize; 2]; 2]> = vec![];
        for t in &costs[2..] {
            let (mut next, mut back) = ([[None; 2]; 2], [[0; 2]; 2]);
            for (x, y, z) in (0..8).map(|n| (n >> 2, n >> 1 & 1, n & 1)) {
                let Some(v) = reach[x][y].map(|v: i32| v + t[x][y][z]) else { continue };
                if next[y][z].is_none_or(|n| v < n) {
                    (next[y][z], back[y][z]) = (Some(v), x);
                }
            }
            reach = next;
            from.push(back);
        }
        for (y, z) in [(0, 0), (0, 1), (1, 0), (1, 1)].into_iter().filter(|&(y, z)| reach[y][z].is_some()) {
            let mut s = vec![0; p];
            (s[p - 2], s[p - 1]) = (y, z);
            for j in (2..p).rev() {
                s[j - 2] = from[j - 2][s[j - 1]][s[j]];
            }
            let v = total(&s);
            if best.as_ref().is_none_or(|b| v < b.0) {
                best = Some((v, s));
            }
        }
    }
    let Some((low, mut s)) = best else { return 0.0 };
    key.iter_mut().zip(&s).for_each(|(k, &s)| *k ^= FLIP[s]);
    (0..p).fold(1.0, |sure, j| {
        s[j] ^= 1;
        let more = total(&s) - low;
        s[j] ^= 1;
        sure / (1.0 + (-more as f32 / 4.0).exp2())
    })
}

pub struct Model {
    costs: Vec<u8>,
    /// Evidence, in quarter bits, that two bytes with this XOR are both text.
    pair: [i32; 256],
}

impl Model {
    /// Quarter bits to encode `c` after `prev`.
    #[inline]
    pub fn cost(&self, prev: u8, c: u8) -> i32 {
        self.costs[(prev as usize) << 8 | c as usize] as i32
    }
    /// Quarter bits to encode `c` out of context.
    #[inline]
    pub fn alone(&self, c: u8) -> i32 {
        self.cost(0xFF, c)
    }
    /// Quarter bits to encode `c` after `last` and `prev`, which between them say more about
    /// the case of a letter than `prev` alone.
    fn cased(&self, last: u8, prev: u8, c: u8) -> i32 {
        let cost = self.cost(prev, c);
        if !c.is_ascii_alphabetic() {
            return cost;
        }
        let (upper, lower) = CASE[kind(last)][kind(prev)];
        cost - member(prev, c) + if c.is_ascii_uppercase() { upper } else { lower }
    }
    /// The key cancels out when bytes one key length apart are XORed, so this finds the
    /// length without knowing the key.
    #[inline]
    pub fn pair(&self, a: u8, b: u8) -> i32 {
        self.pair[(a ^ b) as usize]
    }
}

pub fn model() -> &'static Model {
    static MODEL: OnceLock<Model> = OnceLock::new();
    MODEL.get_or_init(|| {
        let mut t = vec![0; 65536];
        for (i, out) in t.iter_mut().enumerate() {
            let (p, c) = ((i >> 8) as u8, i as u8);
            *out = BIGRAMS[class(p) * 32 + class(c)] - b'0' + member(p, c) as u8;
        }
        let p: Vec<f32> = (0..256).map(|c| (-(t[0xFF00 | c] as f32) / 4.0).exp2()).collect();
        let pair = std::array::from_fn(|x| {
            let same: f32 = (0..256).map(|c| p[c] * p[c ^ x]).sum();
            ((same * 256.0).log2() * 4.0).round().max(-40.0) as i32
        });
        Model { costs: t, pair }
    })
}

/// Quarter bits gained over random for all of `b`.
pub fn gain(b: &[u8]) -> i32 {
    let m = model();
    let Some(&first) = b.first() else { return 0 };
    FLAT - m.alone(first) + b.windows(2).map(|w| FLAT - m.cost(w[0], w[1])).sum::<i32>()
}

/// Average bits per character; real text sits near 4.5, random printable bytes near 7.
pub fn bits(b: &[u8]) -> f32 {
    8.0 - gain(b) as f32 / 4.0 / b.len().max(1) as f32
}

/// The stretch around `at` that reads best as text after `decode(byte, distance from at)`,
/// with its gain in quarter bits. Looks at most `reach` bytes each way.
#[inline(always)]
pub fn extend(b: &[u8], at: usize, reach: usize, decode: impl Fn(u8, isize) -> u8) -> (Range<usize>, i32) {
    let m = model();
    let first = decode(b[at], 0);
    let (mut run, mut prev) = (FLAT - m.alone(first), first);
    let (mut best, mut end) = (run, at + 1);
    for i in at + 1..b.len().min(at + reach) {
        let c = decode(b[i], (i - at) as isize);
        run += FLAT - m.cost(prev, c);
        prev = c;
        if run > best {
            (best, end) = (run, i + 1);
        } else if run < best - DROP {
            break;
        }
    }
    if best <= 0 {
        return (at..at, 0);
    }
    let right = best;
    let (mut run, mut next, mut start) = (0, first, at);
    let (mut left, base) = (0, m.alone(first));
    for i in (at.saturating_sub(reach)..at).rev() {
        let c = decode(b[i], i as isize - at as isize);
        run += FLAT - m.cost(c, next);
        next = c;
        // The new first byte is out of context, and the old one no longer is.
        let total = run + base - m.alone(c);
        if total > left {
            (left, start) = (total, i);
        } else if total < left - DROP {
            break;
        }
    }
    (start..end, right + left)
}

/// The stretch around `at` whose bytes look like text under some key of length `p`, and
/// the evidence for it.
pub fn period(b: &[u8], at: usize, p: usize, reach: usize) -> (Range<usize>, i32) {
    let m = model();
    let score = |i: usize| m.pair(b[i], b[i + p]);
    let last = b.len().saturating_sub(p).min(at + reach);
    // The byte at `at` pairs up with one on either side.
    [Some(at), at.checked_sub(p)]
        .into_iter()
        .flatten()
        .filter(|&from| from < last)
        .map(|from| {
            let (mut run, mut right, mut end) = (0, 0, from);
            for i in from..last {
                run += score(i);
                if run > right {
                    (right, end) = (run, i + 1);
                } else if run < right - DROP {
                    break;
                }
            }
            let (mut run, mut left, mut start) = (0, 0, from);
            for i in (from.saturating_sub(reach)..from).rev() {
                run += score(i);
                if run > left {
                    (left, start) = (run, i);
                } else if run < left - DROP {
                    break;
                }
            }
            (start..end + p, left + right)
        })
        .max_by_key(|r| r.1)
        .unwrap_or((at..at, 0))
}

/// The highest gain of any stretch of `b`, in quarter bits.
pub fn best(b: &[u8]) -> i32 {
    best_range(b).1
}

/// The stretch of `b` with the highest gain.
pub fn best_range(b: &[u8]) -> (Range<usize>, i32) {
    let m = model();
    let (mut run, mut from, mut prev) = (0, 0, 0xFF);
    let (mut best, mut range) = (0, 0..0);
    for (i, &c) in b.iter().enumerate() {
        run += FLAT - m.cost(prev, c);
        if run <= 0 {
            (run, from) = (0, i + 1);
        } else if run > best {
            (best, range) = (run, from..i + 1);
        }
        prev = c;
    }
    (range, best)
}

pub fn printable(b: &[u8]) -> bool {
    b.iter().all(|&c| class(c) < 31)
}

/// Convincing text: every byte printable and language-like as a whole.
pub fn is_text(b: &[u8]) -> bool {
    let b = b.strip_suffix(b"\0").unwrap_or(b);
    b.len() >= 6 && super::distinct(b) >= 4 && printable(b) && gain(b) >= 18 * 4 && bits(b) < 5.6
}

/// How many letter trigrams `b` has, and how many of them are common.
pub fn trigrams(b: &[u8]) -> (usize, usize) {
    let letters = b.windows(3).filter(|w| w.iter().all(u8::is_ascii_alphabetic));
    letters.fold((0, 0), |(n, hits), w| {
        let i = w.iter().fold(0, |a, c| a * 26 + (c.to_ascii_lowercase() - b'a') as usize);
        (n + 1, hits + ((TRIGRAMS[i / 6] - b'0') >> (i % 6) & 1) as usize)
    })
}

/// Quarter bits of evidence that `b` is language rather than bytes picked to resemble it.
/// The bigram model is what keys are fitted to, so this is the independent opinion: common
/// trigrams make up nine in ten of real ones and about half of those in false decodings.
pub fn spelling(b: &[u8]) -> i32 {
    let (n, hits) = trigrams(b);
    hits as i32 * 3 - (n - hits) as i32 * 9
}
