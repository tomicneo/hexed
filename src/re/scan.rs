//! Embedded file formats and well-known crypto constants.
use crate::core::{buffer::Snapshot, jobs::Token, search::chunked};
use aho_corasick::packed;

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub offset: u64,
    pub len: u64,
    pub name: &'static str,
    pub crypto: bool,
}

type Check = fn(&[u8]) -> bool;
const ANY: Check = |_| true;

fn le32(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// Magic bytes with a cheap sanity check on what follows.
const MAGIC: &[(&str, &[u8], Check)] = &[
    ("PE executable", b"MZ", |b| le32(b, 0x3C).is_some_and(|p| p >= 0x40 && b.get(p..p + 4) == Some(b"PE\0\0"))),
    ("ELF", b"\x7FELF", |b| b.len() > 6 && matches!(b[4], 1 | 2) && matches!(b[5], 1 | 2) && b[6] == 1),
    ("Mach-O 64", b"\xCF\xFA\xED\xFE", |b| b.len() > 16 && b[13..16] == [0, 0, 0]),
    ("PNG image", b"\x89PNG\r\n\x1A\n", ANY),
    ("JPEG image", b"\xFF\xD8\xFF", |b| b.len() > 10 && matches!(&b[6..10], b"JFIF" | b"Exif")),
    ("GIF image", b"GIF89a", ANY),
    ("ZIP entry", b"PK\x03\x04", |b| b.len() > 30 && b[4] < 64 && matches!(b[8], 0 | 8 | 12 | 14 | 93 | 95)),
    ("7-Zip archive", b"7z\xBC\xAF\x27\x1C", ANY),
    ("RAR archive", b"Rar!\x1A\x07", ANY),
    ("Cabinet", b"MSCF\0\0\0\0", ANY),
    ("gzip stream", b"\x1F\x8B\x08", |b| b.len() > 10 && b[3] & 0xE0 == 0 && matches!(b[8], 0 | 2 | 4) && (b[9] <= 13 || b[9] == 255)),
    ("bzip2 stream", b"BZh", |b| b.len() > 10 && b[3].is_ascii_digit() && b[4..10] == [0x31, 0x41, 0x59, 0x26, 0x53, 0x59]),
    ("xz stream", b"\xFD7zXZ\0", ANY),
    ("Zstandard frame", b"\x28\xB5\x2F\xFD", ANY),
    ("LZ4 frame", b"\x04\x22\x4D\x18", ANY),
    ("PDF document", b"%PDF-1.", ANY),
    ("SQLite database", b"SQLite format 3\0", ANY),
    ("RIFF container", b"RIFF", |b| b.len() > 12 && matches!(&b[8..12], b"WAVE" | b"AVI " | b"WEBP")),
    ("Ogg stream", b"OggS\0", ANY),
    ("Java class", b"\xCA\xFE\xBA\xBE", |b| b.len() > 8 && b[4..6] == [0, 0] && (45..80).contains(&b[7])),
    ("Lua bytecode", b"\x1BLua", ANY),
    ("SquashFS", b"hsqs", |b| b.len() > 30 && b[28] == 4),
    ("PEM block", b"-----BEGIN ", ANY),
    ("DER certificate", b"\x30\x82", |b| b.len() > 12 && b[4..6] == [0x30, 0x82] && b[8..11] == [0xA0, 3, 2]),
    ("PDB file", b"Microsoft C/C++ MSF 7.00\r\n", ANY),
];

/// Leading bytes of tables as they appear in little-endian binaries.
const CRYPTO: &[(&str, &[u8])] = &[
    ("AES S-box", &[0x63, 0x7C, 0x77, 0x7B, 0xF2, 0x6B, 0x6F, 0xC5, 0x30, 0x01, 0x67, 0x2B]),
    ("AES inverse S-box", &[0x52, 0x09, 0x6A, 0xD5, 0x30, 0x36, 0xA5, 0x38, 0xBF, 0x40, 0xA3, 0x9E]),
    ("AES T-table Te0", &[0xA5, 0x63, 0x63, 0xC6, 0x84, 0x7C, 0x7C, 0xF8]),
    ("SHA-256 K", &[0x98, 0x2F, 0x8A, 0x42, 0x91, 0x44, 0x37, 0x71, 0xCF, 0xFB, 0xC0, 0xB5]),
    ("SHA-256 IV", &[0x67, 0xE6, 0x09, 0x6A, 0x85, 0xAE, 0x67, 0xBB, 0x72, 0xF3, 0x6E, 0x3C]),
    ("SHA-512 K", &[0x22, 0xAE, 0x28, 0xD7, 0x98, 0x2F, 0x8A, 0x42]),
    ("SHA-1 / MD5 IV", &[0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF, 0xFE, 0xDC, 0xBA, 0x98, 0x76, 0x54, 0x32, 0x10]),
    ("MD5 K", &[0x78, 0xA4, 0x6A, 0xD7, 0x56, 0xB7, 0xC7, 0xE8, 0xDB, 0x70, 0x20, 0x24]),
    ("CRC32 table", &[0x00, 0x00, 0x00, 0x00, 0x96, 0x30, 0x07, 0x77, 0x2C, 0x61, 0x0E, 0xEE]),
    ("CRC32C table", &[0x00, 0x00, 0x00, 0x00, 0x03, 0x83, 0x6B, 0xF2, 0xF7, 0x70, 0x3B, 0xE1]),
    ("ChaCha / Salsa20 constant", b"expand 32-byte k"),
    ("Blowfish P-array", &[0x88, 0x6A, 0x3F, 0x24, 0xD3, 0x08, 0xA3, 0x85, 0x2E, 0x8A, 0x19, 0x13]),
    ("DES initial permutation", &[58, 50, 42, 34, 26, 18, 10, 2, 60, 52, 44, 36]),
    ("Base64 alphabet", b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"),
    ("Base64url alphabet", b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"),
    ("SM4 S-box", &[0xD6, 0x90, 0xE9, 0xFE, 0xCC, 0xE1, 0x3D, 0xB7, 0x16, 0xB6, 0x14, 0xC2]),
];

const CHUNK: u64 = 256 << 10;
const TAIL: u64 = 4096;
const LIMIT: usize = 20_000;
/// Bytes of each pattern given to the vectorised search, which wants them short and rare.
const KEY: usize = 3;

fn patterns() -> impl Iterator<Item = &'static [u8]> {
    MAGIC.iter().map(|m| m.1).chain(CRYPTO.iter().map(|c| c.1))
}

/// Where the most telling `KEY` bytes of a pattern are: distinct ones, and not zero.
fn key(p: &[u8]) -> usize {
    let score = |w: &[u8]| (0..KEY).filter(|&i| w[i] != 0 && !w[..i].contains(&w[i])).count();
    // The first of the best.
    (0..=p.len() - KEY).rev().max_by_key(|&i| score(&p[i..i + KEY])).unwrap_or(0)
}

pub fn scan(snap: &Snapshot, token: &Token) -> Vec<Finding> {
    // Every key with the patterns it is part of. Two-byte magics are searched on their own.
    let mut keys: Vec<(&[u8], Vec<(usize, usize)>)> = vec![];
    let mut short = vec![];
    for (id, p) in patterns().enumerate() {
        if p.len() < KEY {
            short.push((id, memchr::memmem::Finder::new(p)));
            continue;
        }
        let at = key(p);
        let k = &p[at..at + KEY];
        match keys.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1.push((id, at)),
            None => keys.push((k, vec![(id, at)])),
        }
    }
    let build = |c: &mut packed::Config| c.builder().extend(keys.iter().map(|k| k.0)).build();
    // Without the vector instructions there is only the slower kind.
    let any = build(&mut packed::Config::new()).or_else(|| build(packed::Config::new().only_rabin_karp(true))).expect("static patterns");
    let all: Vec<&[u8]> = patterns().collect();

    token.set_total(snap.len());
    let parts = chunked(0..snap.len(), CHUNK, token, || false, |base| {
        let mut out = vec![];
        let b = snap.slice(base..base + CHUNK + TAIL);
        let mut check = |id: usize, at: usize| {
            if at as u64 >= CHUNK || !b[at..].starts_with(all[id]) {
                return;
            }
            let (name, crypto, ok) = match MAGIC.get(id) {
                Some((n, _, check)) => (*n, false, check(&b[at..])),
                None => (CRYPTO[id - MAGIC.len()].0, true, true),
            };
            if ok {
                out.push(Finding { offset: base + at as u64, len: all[id].len() as u64, name, crypto });
            }
        };
        let mut from = 0;
        while let Some(m) = any.find_in(&*b, (from..b.len()).into()) {
            // A plain iterator would skip a key that overlaps this one.
            from = m.start() + 1;
            for &(id, at) in &keys[m.pattern().as_usize()].1 {
                if let Some(start) = m.start().checked_sub(at) {
                    check(id, start);
                }
            }
        }
        for (id, f) in &short {
            f.find_iter(&*b).for_each(|at| check(*id, at));
        }
        out.sort_by_key(|f| f.offset);
        out
    });
    let mut out: Vec<Finding> = parts.into_iter().flatten().collect();
    out.truncate(LIMIT);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_validates() {
        let mut v = b"MZ not really".to_vec();
        v.resize(100, 0);
        v.extend(b"\x89PNG\r\n\x1A\n....expand 32-byte k");
        let f = scan(&Snapshot::from_vec(v), &Token::default());
        assert_eq!(f.iter().map(|f| (f.offset, f.name, f.crypto)).collect::<Vec<_>>(), [(100, "PNG image", false), (112, "ChaCha / Salsa20 constant", true)]);
    }

    #[test]
    fn recognises_a_real_executable() {
        let f = scan(&Snapshot::from_vec(crate::re::image::tests::own_binary()), &Token::default());
        assert_eq!(f[0].offset, 0);
    }

    #[test]
    fn agrees_with_a_naive_scan() {
        let mut seed = 0x9E3779B97F4A7C15u64;
        let mut rnd = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n
        };
        let all: Vec<&[u8]> = patterns().collect();
        let mut v = vec![0; CHUNK as usize * 6 + 1234];
        for i in 0..40_000 {
            // Whole and cut short, on top of each other, and most of all around chunk edges.
            let p = all[i % all.len()];
            let at = if i % 2 == 0 { rnd(v.len() - 100) } else { (1 + rnd(v.len() / CHUNK as usize - 1)) * CHUNK as usize - rnd(80) };
            let n = if rnd(3) == 0 { rnd(p.len()) } else { p.len() };
            v[at..at + n].copy_from_slice(&p[..n]);
        }
        let mut want = vec![];
        for at in 0..v.len() {
            for (id, p) in all.iter().enumerate().filter(|(_, p)| v[at..].starts_with(p)) {
                let end = (at + TAIL as usize).min(v.len());
                if MAGIC.get(id).is_none_or(|m| m.2(&v[at..end])) {
                    want.push((at as u64, p.len() as u64, id >= MAGIC.len()));
                }
            }
        }
        want.truncate(LIMIT);
        let got: Vec<_> = scan(&Snapshot::from_vec(v), &Token::default()).iter().map(|f| (f.offset, f.len, f.crypto)).collect();
        assert!(want.len() > 5000, "{}", want.len());
        assert_eq!(got.len(), want.len());
        assert!(got == want);
    }
}
