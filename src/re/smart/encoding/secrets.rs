//! Keys, digests and signatures, named by the structures that hold them.
//!
//! High entropy alone says nothing in a binary full of GUIDs and hashes, so a block is
//! reported only when DER, a CryptoAPI header or an exact length field announces it.
use super::{Ctx, Suggestion, distinct, insight, le32};
use crate::re::smart::Insight;
use std::ops::Range;

/// Enough to reach the header of an RSA-4096 value from inside it.
const BACK: usize = 560;

/// DER contents of the algorithm identifiers that precede a digest.
const DIGESTS: &[(&[u8], &str, u8)] = &[
    (&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 2, 5], "MD5", 16),
    (&[0x2B, 0x0E, 3, 2, 0x1A], "SHA-1", 20),
    (&[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 1], "SHA-256", 32),
    (&[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 2], "SHA-384", 48),
    (&[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 3], "SHA-512", 64),
];
/// 1.2.840.113549.1, without the last two arcs.
const PKCS: [u8; 7] = [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1];

pub fn detect(ctx: &Ctx, out: &mut Vec<Insight>) {
    if ctx.exec {
        return;
    }
    let (b, at, base) = ctx.window(BACK as u64, BACK as u64 * 2);
    let Some((title, detail, r, confidence)) = digest(&b, at).or_else(|| rsa_der(&b, at)).or_else(|| rsa_blob(&b, at)).or_else(|| sized(ctx, &b, at, base)) else { return };
    let range = base + r.start as u64..base + r.end as u64;
    let copy = super::hex_string(&b[r]);
    out.push(insight("secret", title, detail, range, confidence, Some(("Copy as hex", Suggestion::Copy(copy)))));
}

type Found = (String, String, Range<usize>, f32);

/// An OCTET STRING of digest size right after a digest algorithm.
fn digest(b: &[u8], at: usize) -> Option<Found> {
    (at.saturating_sub(65)..at).rev().filter(|&h| b[h] == 4).find_map(|h| {
        let n = *b.get(h + 1)?;
        let r = h + 2..h + 2 + n as usize;
        if !matches!(n, 16 | 20 | 32 | 48 | 64) || !r.contains(&at) || r.end > b.len() {
            return None;
        }
        let head = &b[..h];
        if head.strip_suffix(&[0x31, n + 2]).is_some_and(|p| p.ends_with(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 1, 9, 4])) {
            let name = DIGESTS.iter().find(|d| d.2 == n)?.1;
            return Some((format!("{name} message digest"), "Value of the PKCS #9 messageDigest attribute".into(), r, 0.98));
        }
        let head = head.strip_suffix(&[5, 0]).unwrap_or(head);
        let d = DIGESTS.iter().find(|d| d.2 == n && head.ends_with(d.0))?;
        Some((format!("{} digest", d.1), format!("{n}-byte OCTET STRING after the {} algorithm identifier", d.1), r, 0.98))
    })
}

/// RSA moduli and signatures in certificates and PKCS #7 blobs.
fn rsa_der(b: &[u8], at: usize) -> Option<Found> {
    (at.saturating_sub(520)..at).rev().filter(|&h| b.get(h + 1) == Some(&0x82)).find_map(|h| {
        let n = u16::from_be_bytes([*b.get(h + 2)?, *b.get(h + 3)?]) as usize;
        // INTEGER and BIT STRING carry a leading zero.
        let pad = matches!(b[h], 2 | 3) as usize;
        let r = h + 4 + pad..h + 4 + n;
        let size = n.checked_sub(pad)?;
        if !matches!(size, 256 | 384 | 512) || !r.contains(&at) || pad == 1 && b[h + 4] != 0 {
            return None;
        }
        let bits = size * 8;
        let algorithm = b[..h].strip_suffix(&[5, 0]).and_then(|p| p.split_last()).filter(|p| p.1.ends_with(&[&PKCS[..], &[1]].concat())).map(|p| *p.0);
        match (b[h], algorithm) {
            (2, _) => {
                let e = b.get(r.end..)?;
                let len = *e.get(1)? as usize;
                let e = e.get(2..2 + len).filter(|_| e[0] == 2 && (1..=4).contains(&len))?;
                let e = e.iter().fold(0u32, |a, &x| a << 8 | x as u32);
                Some((format!("RSA-{bits} modulus"), format!("DER INTEGER followed by the public exponent {e}"), r.clone(), 0.98)).filter(|_| r.end <= b.len())
            }
            (3 | 4, Some(a)) if r.end <= b.len() => {
                let hash = match a {
                    5 => " with SHA-1",
                    11 => " with SHA-256",
                    12 => " with SHA-384",
                    13 => " with SHA-512",
                    1 => "",
                    _ => return None,
                };
                Some((format!("RSA-{bits} signature"), format!("Follows the algorithm identifier for RSA{hash}"), r, 0.98))
            }
            _ => None,
        }
    })
}

/// CryptoAPI and CNG key blobs: `RSA1`, bit length, then a layout that depends on the API.
fn rsa_blob(b: &[u8], at: usize) -> Option<Found> {
    let lo = at.saturating_sub(BACK);
    let h = memchr::memmem::rfind_iter(&b[lo..b.len().min(at + 4)], b"RSA").map(|i| lo + i).find(|&i| matches!(b.get(i + 3), Some(b'1' | b'2' | b'3')))?;
    let bits = le32(b, h + 4)? as usize;
    let n = bits / 8;
    if !(384..=16384).contains(&bits) || bits % 64 != 0 {
        return None;
    }
    let kind = if b[h + 3] == b'1' { "public" } else { "private" };
    // CNG states the sizes; CryptoAPI has the exponent there instead.
    let cng = le32(b, h + 12) == Some(n as u32);
    let head = if cng { 24 + le32(b, h + 8)?.min(8) as usize } else { 12 };
    let r = h..(h + head + n).min(b.len());
    let e = le32(b, h + 8)?;
    let detail = if cng { "CNG key blob header with matching modulus size".into() } else { format!("CryptoAPI key blob, public exponent {e}") };
    let sane = cng || e % 2 == 1 && e < 1 << 24;
    (sane && r.contains(&at)).then(|| (format!("RSA-{bits} {kind} key"), detail, r, 0.97))
}

/// A random-looking block whose size is stated by the integer in front of it.
fn sized(ctx: &Ctx, b: &[u8], at: usize, base: u64) -> Option<Found> {
    // Unaligned integers of this kind are mostly immediates in code.
    (at.saturating_sub(63)..=at).rev().filter(|&s| (base + s as u64) % 4 == 0).find_map(|s| {
        let n = le32(b, s.checked_sub(4)?)? as usize;
        // Short blocks are too easily code when nothing says that this is data.
        if !matches!(n, 16 | 20 | 24 | 32 | 48 | 64) || n < 32 && !ctx.mapped || at >= s + n || !random(b.get(s..s + n)?) {
            return None;
        }
        if n == 32 && build_hash(ctx).is_some_and(|h| h == base + s as u64 - 4) {
            let detail = "Reproducible-build entry (type 16) of the PE debug directory";
            return Some(("Hash identifying this build".into(), detail.into(), s..s + n, 0.98));
        }
        let what = match n {
            16 => "key, IV or MD5",
            20 => "SHA-1",
            24 => "AES-192 or 3DES key",
            32 => "AES-256 key or SHA-256",
            48 => "SHA-384 or key and IV",
            _ => "SHA-512 or HMAC key",
        };
        Some((format!("{n} random bytes, {what} sized"), format!("The 32-bit length {n} sits right before them"), s..s + n, 0.75))
    })
}

/// File offset of the hash record that linkers store with `/Brepro`: a length and the hash.
/// Every recent Windows binary has one, and it looks exactly like a stored key.
fn build_hash(ctx: &Ctx) -> Option<u64> {
    let head = ctx.snap.slice(0..4096);
    let word = |at: usize| Some(u16::from_le_bytes([*head.get(at)?, *head.get(at + 1)?]) as usize);
    let pe = le32(&head, 0x3C).filter(|_| head.starts_with(b"MZ"))? as usize;
    head.get(pe..)?.starts_with(b"PE\0\0").then_some(())?;
    let directories = pe + 24 + if word(pe + 24)? == 0x20B { 112 } else { 96 };
    let (rva, size) = (le32(&head, directories + 48)?, le32(&head, directories + 52)?);
    let sections = pe + 24 + word(pe + 20)?;
    let table = (0..word(pe + 6)?.min(96)).map_while(|i| {
        let s = sections + i * 40;
        Some((le32(&head, s + 12)?, le32(&head, s + 16)?, le32(&head, s + 20)?))
    });
    let at = table.filter_map(|(va, raw, offset)| rva.checked_sub(va).filter(|&d| d < raw).map(|d| offset as u64 + d as u64)).next()?;
    let entries = ctx.snap.slice(at..at + size.min(28 * 16) as u64);
    entries.chunks_exact(28).find(|e| le32(e, 12) == Some(16)).and_then(|e| le32(e, 24)).map(u64::from)
}

/// Spread like the output of a cipher rather than like code, text or a GUID.
pub fn random(b: &[u8]) -> bool {
    let n = b.len();
    let guid = n == 16 && (matches!(b[7] >> 4, 1..=5) && b[8] >> 6 == 2 || matches!(b[6] >> 4, 1..=5) && b[8] >> 6 == 2);
    let high = b.iter().filter(|&&x| x >= 0x80).count();
    let mut counts = [0u8; 256];
    b.iter().for_each(|&x| counts[x as usize] += 1);
    let ones: u32 = b.iter().map(|x| x.count_ones()).sum();
    // x64 code: a REX prefix and a common opcode.
    const OPCODES: &[u8] = &[
        0x01, 0x03, 0x0B, 0x0F, 0x23, 0x29, 0x2B, 0x31, 0x33, 0x39, 0x3B, 0x63, 0x83, 0x84, 0x85, 0x88, 0x89, 0x8B, 0x8D, 0xC1, 0xC7, 0xD3, 0xF7, 0xFF,
    ];
    let code = b.windows(2).filter(|w| matches!(w[0], 0x41 | 0x44 | 0x45 | 0x48 | 0x49 | 0x4C | 0x4D) && OPCODES.contains(&w[1])).count() > n / 48;
    !guid
        && !code
        && distinct(b) * 100 >= n * if n <= 32 { 82 } else { 80 }
        && counts[0] <= 1
        // Code repeats its prefixes and opcodes.
        && counts.iter().all(|&c| c <= 2 + (n > 32) as u8)
        && (n / 4..=n - n / 4).contains(&high)
        && (n * 3..=n * 5).contains(&(ones as usize))
}
