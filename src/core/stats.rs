//! Entropy, byte-class overview, histogram and hashes.
use super::{buffer::Snapshot, jobs::Token};
use rayon::prelude::*;
use sha2::Digest;
use std::ops::Range;

/// Most bytes sampled per overview bucket, so huge files stay quick.
const SAMPLE: u64 = 64 << 10;

pub fn histogram(data: &[u8]) -> [u64; 256] {
    // Four lanes avoid store-to-load stalls on runs of one value.
    let mut lanes = [[0u32; 256]; 4];
    let mut out = [0u64; 256];
    for big in data.chunks(1 << 30) {
        let mut it = big.chunks_exact(4);
        for c in &mut it {
            for k in 0..4 {
                lanes[k][c[k] as usize] += 1;
            }
        }
        it.remainder().iter().for_each(|&b| lanes[0][b as usize] += 1);
        for l in &mut lanes {
            for (o, v) in out.iter_mut().zip(l.iter_mut()) {
                *o += std::mem::take(v) as u64;
            }
        }
    }
    out
}

/// Shannon entropy in bits per byte, 0..=8.
pub fn entropy(h: &[u64; 256]) -> f32 {
    let n: u64 = h.iter().sum();
    if n == 0 {
        return 0.0;
    }
    let e: f64 = h
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = c as f64 / n as f64;
            -p * p.log2()
        })
        .sum();
    e.abs() as f32
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Bucket {
    /// 0..=1, normalised by what a sample of this size could reach.
    pub entropy: f32,
    pub zero: f32,
    pub ascii: f32,
    pub high: f32,
}

#[derive(Clone, Default)]
pub struct Overview {
    pub buckets: Vec<Bucket>,
    pub bucket_len: f64,
}

pub fn overview(snap: &Snapshot, want: usize, token: &Token) -> Overview {
    let len = snap.len();
    if len == 0 {
        return Overview::default();
    }
    let n = want.min((len / 16).max(1) as usize).max(1);
    let bucket_len = len as f64 / n as f64;
    let buckets = (0..n)
        .into_par_iter()
        .map(|i| {
            if token.cancelled() {
                return Bucket::default();
            }
            let a = (i as f64 * bucket_len) as u64;
            let b = (((i + 1) as f64 * bucket_len) as u64).min(a + SAMPLE).min(len);
            let data = snap.slice(a..b);
            let total = data.len().max(1) as f32;
            let h = histogram(&data);
            let sum = |r: Range<usize>| h[r].iter().sum::<u64>() as f32 / total;
            Bucket {
                entropy: entropy(&h) / total.log2().clamp(1.0, 8.0),
                zero: h[0] as f32 / total,
                ascii: sum(0x20..0x7F),
                high: sum(0x80..0x100),
            }
        })
        .collect();
    Overview { buckets, bucket_len }
}

#[derive(Clone)]
pub struct Digests {
    pub range: Range<u64>,
    pub entropy: f32,
    pub histogram: Box<[u64; 256]>,
    /// `(name, lowercase hex)`.
    pub hashes: Vec<(&'static str, String)>,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn digests(snap: &Snapshot, range: Range<u64>, token: &Token) -> Digests {
    type Hash<'a> = (&'static str, Box<dyn Fn(&mut dyn FnMut(&mut dyn FnMut(&[u8]))) -> String + Send + Sync + 'a>);
    // Each hash streams the range on its own thread.
    fn stream(snap: &Snapshot, range: &Range<u64>, token: &Token, sink: &mut dyn FnMut(&[u8])) {
        for part in snap.chunks(range.clone()).flat_map(|c| c.chunks(1 << 20)) {
            if token.cancelled() {
                return;
            }
            sink(part);
            token.advance(part.len() as u64);
        }
    }
    fn run<D: Digest>() -> Box<dyn Fn(&mut dyn FnMut(&mut dyn FnMut(&[u8]))) -> String + Send + Sync> {
        Box::new(|feed| {
            let mut d = D::new();
            feed(&mut |c| d.update(c));
            hex(&d.finalize())
        })
    }
    let algos: Vec<Hash> = vec![
        ("CRC32", Box::new(|feed| {
            let mut d = crc32fast::Hasher::new();
            feed(&mut |c| d.update(c));
            format!("{:08x}", d.finalize())
        })),
        ("MD5", run::<md5::Md5>()),
        ("SHA-1", run::<sha1::Sha1>()),
        ("SHA-256", run::<sha2::Sha256>()),
    ];
    token.set_total((range.end - range.start) * (algos.len() as u64 + 1));
    let (hashes, histogram) = rayon::join(
        || algos.par_iter().map(|(n, f)| (*n, f(&mut |sink| stream(snap, &range, token, sink)))).collect(),
        || {
            let mut h = Box::new([0u64; 256]);
            stream(snap, &range, token, &mut |c| {
                histogram(c).iter().zip(h.iter_mut()).for_each(|(a, b)| *b += a);
            });
            h
        },
    );
    Digests { entropy: entropy(&histogram), histogram, hashes, range }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entropy_bounds() {
        assert_eq!(entropy(&histogram(&[7; 100])), 0.0);
        let all: Vec<u8> = (0..=255).cycle().take(1025).collect();
        assert!((entropy(&histogram(&all[..1024])) - 8.0).abs() < 1e-5);
        assert_eq!(histogram(&all).iter().sum::<u64>(), 1025);
        assert_eq!(histogram(&all)[0], 5);
    }

    #[test]
    fn known_hashes() {
        let s = Snapshot::from_vec(b"abc".to_vec());
        let d = digests(&s, 0..3, &Token::default());
        let get = |n: &str| d.hashes.iter().find(|h| h.0 == n).unwrap().1.clone();
        assert_eq!(get("CRC32"), "352441c2");
        assert_eq!(get("MD5"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(get("SHA-1"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(get("SHA-256"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn overview_classifies() {
        let mut v = vec![0u8; 4096];
        v.extend(std::iter::repeat_n(b'A', 4096));
        let o = overview(&Snapshot::from_vec(v), 2, &Token::default());
        assert_eq!(o.buckets.len(), 2);
        assert_eq!((o.buckets[0].zero, o.buckets[1].ascii), (1.0, 1.0));
        assert!(overview(&Snapshot::from_vec(vec![]), 10, &Token::default()).buckets.is_empty());
    }
}
