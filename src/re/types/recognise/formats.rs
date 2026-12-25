//! Structures of file formats, keys, security data and the C++ runtime.
use super::{How::*, windows::need, *};
use view::Look;

const fn check(size: u32, align: u8, how: How, run: fn(&View, usize) -> Option<Fit>) -> Check {
    Check { size: (size, size), align: (align, align), how, run }
}

pub const CHECKS: &[Check] = &[
    check(64, 1, Solid, dos_header),
    check(264, 1, Solid, nt_headers),
    check(40, 1, Solid, section_header),
    check(20, 4, Plain, import_descriptor),
    check(280, 1, Solid, rsds),
    check(14, 1, Solid, bitmap_file),
    check(124, 1, Solid, bitmap_info),
    check(52, 4, Solid, fixed_file_info),
    check(8, 1, Solid, blob_header),
    check(12, 1, Solid, rsa_key),
    check(28, 1, Solid, bcrypt_key),
    check(68, 1, Plain, sid),
    check(2048, 1, Plain, acl),
    check(20, 1, Solid, security_descriptor),
    Check { size: (20, 24), align: (4, 4), how: Solid, run: object_locator },
    Check { size: (264, 272), align: (4, 8), how: Solid, run: type_descriptor },
    Check { size: (16, 16), align: (4, 4), how: Solid, run: class_hierarchy },
    Check { size: (36, 40), align: (4, 4), how: Solid, run: func_info },
];

/// Machine field of a PE header.
pub fn machine(m: u16) -> Option<&'static str> {
    Some(match m {
        0x14C => "x86",
        0x8664 => "x64",
        0xAA64 => "ARM64",
        0xA641 => "ARM64EC",
        0x1C0 | 0x1C2 | 0x1C4 => "ARM",
        0x200 => "Itanium",
        0xEBC => "EFI byte code",
        _ => return None,
    })
}

fn dos_header(v: &View, b: usize) -> Option<Fit> {
    need!(v.u16(b)? == 0x5A4D);
    let nt = v.u32(b + 0x3C)? as u64;
    need!((0x40..0x1_0000).contains(&nt));
    // The NT headers may lie beyond the bytes at hand.
    let h = v.space.peek(v.start + b as u64 + nt, 6);
    need!(h.len() == 6 && h[..4] == *b"PE\0\0");
    let m = machine(u16::from_le_bytes([h[4], h[5]]))?;
    fit("IMAGE_DOS_HEADER", 64, 60.0, format!("Begins with MZ, and e_lfanew leads to the NT headers of a program for {m}"))
}

fn nt_headers(v: &View, b: usize) -> Option<Fit> {
    need!(v.u32(b)? == 0x4550);
    let m = machine(v.u16(b + 4)?)?;
    let (n, opt, magic) = (v.u16(b + 6)?, v.u16(b + 20)?, v.u16(b + 24)?);
    let (ty, len) = match magic {
        0x20B => ("IMAGE_NT_HEADERS64", 264),
        0x10B => ("IMAGE_NT_HEADERS32", 248),
        _ => return None,
    };
    need!(n <= 96 && opt >= 96);
    fit(ty, len, 70.0, format!("PE signature, {m} code and {n} sections"))
}

fn section_header(v: &View, b: usize) -> Option<Fit> {
    let flags = v.u32(b + 36)?;
    // Some access right, some kind of content, and none of the reserved bits.
    need!(flags & 0xF000_0000 != 0 && flags & 0xE0 != 0 && flags & 0x00F0_0417 == 0);
    let name = v.bytes(b, 8)?;
    let n = name.iter().position(|&c| c == 0).unwrap_or(8);
    need!(n > 0 && name[..n].iter().all(|c| (0x21..0x7F).contains(c)) && name[n..].iter().all(|&c| c == 0));
    let (vsize, rva, size, raw) = (v.u32(b + 8)?, v.u32(b + 12)?, v.u32(b + 16)?, v.u32(b + 20)?);
    need!(rva != 0 && rva & 0xFFF == 0 && rva < 0x8000_0000 && size & 0x1FF == 0 && raw & 0x1FF == 0 && vsize < 0x8000_0000);
    need!((vsize != 0 || size != 0) && (size == 0 || size <= vsize.next_multiple_of(0x1000).max(0x1000) || vsize == 0) && v.zero(b + 24, 12));
    let name = String::from_utf8_lossy(&name[..n]).into_owned();
    let why = format!("Page-aligned address, sector-aligned file position and valid flags for a section called {name}");
    Some(Fit { name, ..fit("IMAGE_SECTION_HEADER", 40, 70.0, why)? })
}

/// Import descriptors of a program whose headers did not lead here, such as one unpacked in memory.
fn import_descriptor(v: &View, b: usize) -> Option<Fit> {
    let one = |b: usize| -> Option<[u32; 3]> {
        let f = |i: usize| v.u32(b + i * 4);
        let (look, stamp, chain, name, iat) = (f(0)?, f(1)?, f(2)?, f(3)?, f(4)?);
        let rva = |r: u32| (0x200..0x4000_0000).contains(&r);
        need!((stamp == 0 || stamp == u32::MAX) && (chain == 0 || chain == u32::MAX) && rva(name) && rva(iat) && iat % 4 == 0 && (look == 0 || (rva(look) && look % 4 == 0)));
        need!(look != iat && name != iat && name != look && look.max(iat).max(name) - iat.min(name) < 0x200_0000);
        Some([look, name, iat])
    };
    let [look, name, iat] = one(b)?;
    // Where the name would be: in this image, or in a dump whose layout is that of memory.
    let dll = |at: u64| {
        need!(at.checked_sub(1).and_then(|b| v.space.snap.byte(b)).is_none_or(|c| !view::printable(c)));
        let t = v.space.text(at)?.1.text;
        let l = t.to_ascii_lowercase();
        (l.ends_with(".dll") || l.ends_with(".exe") || l.ends_with(".sys") || l.ends_with(".drv")).then_some(t)
    };
    let mapped = |rva: u32| v.space.image.and_then(|i| i.section_of(i.base.wrapping_add(rva as u64)).and(i.va_to_offset(i.base.wrapping_add(rva as u64))));
    let own = mapped(name).filter(|_| mapped(iat).is_some() && (look == 0 || mapped(look).is_some()));
    if let Some(d) = own.and_then(dll).or_else(|| dll(name as u64)) {
        return Some(Fit { name: format!("Imports from {d}"), ..fit("IMAGE_IMPORT_DESCRIPTOR", 20, 60.0, format!("Its name field leads to \"{d}\""))? });
    }
    // Without a name to follow, a table of them ending in an empty one has to do.
    let mut n = 1;
    let mut end = b + 20;
    while n < 64 && one(end).is_some() {
        n += 1;
        end += 20;
    }
    let mut start = b;
    while n < 64 && start >= 20 && one(start - 20).is_some() {
        n += 1;
        start -= 20;
    }
    need!(n >= 2);
    let ended = v.zero(end, 20);
    fit("IMAGE_IMPORT_DESCRIPTOR", 20, 8.0 + 6.0 * n.min(5) as f32 + if ended { 8.0 } else { 0.0 }, format!("One of {n} records in a row that fit"))
}

fn rsds(v: &View, b: usize) -> Option<Fit> {
    need!(v.u32(b)? == 0x5344_5352);
    need!(v.u32(b + 20)? < 0x1_0000);
    let (_, t) = v.space.text(v.start + b as u64 + 24)?;
    Some(Fit { name: "PDB reference".into(), ..fit("CV_INFO_PDB70", 24 + t.text.len() + 1, 60.0, format!("RSDS signature, then the PDB path {}", t.text))? })
}

fn bitmap_file(v: &View, b: usize) -> Option<Fit> {
    need!(v.u16(b)? == 0x4D42 && v.u32(b + 6)? == 0);
    let (size, bits) = (v.u32(b + 2)?, v.u32(b + 10)?);
    need!((26..0x1000).contains(&bits) && size > bits && matches!(v.u32(b + 14)?, 12 | 40 | 52 | 56 | 108 | 124));
    fit("BITMAPFILEHEADER", 14, 50.0, format!("Begins with BM, a file of {size} bytes with its pixels at {bits}"))
}

fn bitmap_info(v: &View, b: usize) -> Option<Fit> {
    let size = v.u32(b)?;
    let ty = match size {
        40 => "BITMAPINFOHEADER",
        108 => "BITMAPV4HEADER",
        124 => "BITMAPV5HEADER",
        _ => return None,
    };
    let (w, h) = (v.u32(b + 4)?, v.u32(b + 8)? as i32);
    let (planes, bpp, packing) = (v.u16(b + 12)?, v.u16(b + 14)?, v.u32(b + 16)?);
    need!((1..=0xFFFF).contains(&w) && h != 0 && h.unsigned_abs() <= 0xFFFF && planes == 1);
    need!(matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32) && packing <= 6 && v.u32(b + 32)? <= 256);
    fit(ty, size as usize, 60.0, format!("Starts with its own size, {size}, for {w} x {} pixels of {bpp} bits", h.unsigned_abs()))
}

fn fixed_file_info(v: &View, b: usize) -> Option<Fit> {
    need!(v.u32(b)? == 0xFEEF_04BD && v.u32(b + 4)? == 0x1_0000);
    let (hi, lo) = (v.u32(b + 8)?, v.u32(b + 12)?);
    fit("VS_FIXEDFILEINFO", 52, 64.0, format!("Signature FEEF04BD, file version {}.{}.{}.{}", hi >> 16, hi & 0xFFFF, lo >> 16, lo & 0xFFFF))
}

fn algorithm(id: u32) -> Option<&'static str> {
    Some(match id {
        0x2400 => "RSA signature",
        0xA400 => "RSA key exchange",
        0x2200 => "DSA",
        0xAA01 | 0xAA02 => "Diffie-Hellman",
        0x6601 => "DES",
        0x6602 => "RC2",
        0x6603 => "3DES",
        0x660E => "AES-128",
        0x660F => "AES-192",
        0x6610 => "AES-256",
        0x6801 => "RC4",
        _ => return None,
    })
}

fn blob_header(v: &View, b: usize) -> Option<Fit> {
    let kind = match v.u8(b)? {
        1 => "wrapped key",
        6 => "public key",
        7 => "private key",
        8 => "plain key",
        _ => return None,
    };
    need!(v.u8(b + 1)? == 2 && v.u16(b + 2)? == 0);
    let alg = algorithm(v.u32(b + 4)?)?;
    let magic = v.u32(b + 8);
    let bits = match v.u8(b)? {
        6 | 7 if matches!(magic, Some(0x3141_5352 | 0x3241_5352)) => 60.0,
        // PLAINTEXTKEYBLOB: the key's length in bytes.
        8 if matches!(magic, Some(5 | 7 | 8 | 16 | 24 | 32)) => 45.0,
        _ => 26.0,
    };
    fit("BLOBHEADER", 8, bits, format!("A CryptoAPI {kind} blob for {alg}"))
}

fn rsa_key(v: &View, b: usize) -> Option<Fit> {
    let secret = match v.u32(b)? {
        0x3141_5352 => "public",
        0x3241_5352 => "private",
        _ => return None,
    };
    let (n, e) = (v.u32(b + 4)?, v.u32(b + 8)?);
    need!((384..=16384).contains(&n) && n.is_multiple_of(8) && e & 1 == 1 && e > 1);
    // BCRYPT_RSAKEY_BLOB has byte counts where this has the exponent.
    need!(!(e == 3 && v.u32(b + 12) == Some(n / 8)));
    fit("RSAPUBKEY", 12, 55.0, format!("A {n}-bit RSA {secret} key with exponent {e}"))
}

fn bcrypt_key(v: &View, b: usize) -> Option<Fit> {
    let magic = v.u32(b)?;
    if magic >> 24 == 0x33 || matches!(magic, 0x3141_5352 | 0x3241_5352) {
        // RSA1, RSA2, RSA3
        need!(magic & 0xFF_FFFF == 0x41_5352);
        let (n, e, m, p, q) = (v.u32(b + 4)?, v.u32(b + 8)?, v.u32(b + 12)?, v.u32(b + 16)?, v.u32(b + 20)?);
        need!((384..=16384).contains(&n) && (1..=8).contains(&e) && m == n.div_ceil(8) && (p == 0 || p <= m) && (q == 0 || q <= m));
        return fit("BCRYPT_RSAKEY_BLOB", 24, 60.0, format!("A {n}-bit RSA key, with sizes that agree"));
    }
    let curve = match magic {
        0x3153_4345 | 0x3253_4345 | 0x314B_4345 | 0x324B_4345 => 32,
        0x3353_4345 | 0x3453_4345 | 0x334B_4345 | 0x344B_4345 => 48,
        0x3553_4345 | 0x3653_4345 | 0x354B_4345 | 0x364B_4345 => 66,
        _ => return None,
    };
    need!(v.u32(b + 4)? == curve);
    fit("BCRYPT_ECCKEY_BLOB", 8, 55.0, format!("An elliptic curve key with {curve}-byte numbers"))
}

struct Sid {
    len: usize,
    text: String,
    bits: f32,
}

fn parse_sid(b: &[u8]) -> Option<Sid> {
    let n = *b.get(1)? as usize;
    need!(b[0] == 1 && (1..=15).contains(&n) && b.get(2..7)? == [0; 5]);
    let sub: Vec<u32> = b.get(8..8 + n * 4)?.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
    // Authorities have few members, each with a known shape.
    let (ok, more) = match (b[7], sub[0]) {
        (0 | 2, 0) | (3, 0..=4) => (n == 1, 0.0),
        (1, 0) => (n == 1, 0.0),
        (5, 32) => (n == 2 && (500..1000).contains(&sub[1]), 18.0),
        (5, 21) => (n >= 4, 12.0),
        (5, 80 | 82 | 83 | 90 | 96 | 97 | 99 | 113 | 114 | 116) => (n <= 8, 8.0),
        (5, 5) => (n == 3, 10.0),
        (5, 1..=33) => (n == 1, 8.0),
        (5, 64 | 65) => (n == 2, 8.0),
        (15, 2 | 3) => (n >= 2, 10.0),
        (16, l) => (n == 1 && l & 0xFFF == 0 && l <= 0x7000 || l == 0x2100 || l == 0x2010, 6.0),
        (18, 1..=6) => (n == 1, 2.0),
        _ => (false, 0.0),
    };
    need!(ok);
    let text = sub.iter().fold(format!("S-1-{}", b[7]), |s, x| format!("{s}-{x}"));
    Some(Sid { len: 8 + n * 4, text, bits: 26.0 + more + if b[7] == 0 { -8.0 } else { 0.0 } })
}

/// Who a well-known SID stands for.
fn who(sid: &str) -> &'static str {
    match sid {
        "S-1-0-0" => " (nobody)",
        "S-1-1-0" => " (Everyone)",
        "S-1-3-0" => " (creator owner)",
        "S-1-5-7" => " (anonymous)",
        "S-1-5-11" => " (authenticated users)",
        "S-1-5-18" => " (SYSTEM)",
        "S-1-5-19" => " (local service)",
        "S-1-5-20" => " (network service)",
        "S-1-5-32-544" => " (administrators)",
        "S-1-5-32-545" => " (users)",
        "S-1-15-2-1" => " (all app packages)",
        "S-1-16-4096" => " (low integrity)",
        "S-1-16-8192" => " (medium integrity)",
        "S-1-16-12288" => " (high integrity)",
        "S-1-16-16384" => " (system integrity)",
        _ => "",
    }
}

fn sid(v: &View, b: usize) -> Option<Fit> {
    need!(v.u8(b)? == 1 && v.u16(b + 2)? == 0);
    let s = parse_sid(&v.buf[b..])?;
    fit("SID", s.len, s.bits, format!("Reads as {}{}", s.text, who(&s.text)))
}

/// Length, entries, and evidence.
fn parse_acl(b: &[u8]) -> Option<(usize, usize, f32)> {
    let w = |i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize);
    let (size, count) = (w(2)?, w(4)?);
    need!(matches!(b[0], 2 | 4) && b[1] == 0 && w(6)? == 0 && size >= 8 && size % 4 == 0 && (1..=512).contains(&count) && count * 12 + 8 <= size);
    let mut at = 8;
    let mut bits = 14.0;
    for _ in 0..count {
        let (kind, len) = (*b.get(at)?, w(at + 2)?);
        need!(len >= 12 && len % 4 == 0 && at + len <= size);
        // Object entries carry GUIDs in front of the SID.
        if matches!(kind, 0..=3 | 9..=10 | 13 | 17..=20) {
            bits += parse_sid(b.get(at + 8..)?)?.bits;
        } else {
            need!(kind <= 21);
        }
        at += len;
    }
    Some((size, count, bits.min(60.0)))
}

fn acl(v: &View, b: usize) -> Option<Fit> {
    need!(matches!(v.u8(b)?, 2 | 4) && v.u8(b + 1)? == 0 && v.u16(b + 6)? == 0);
    let (size, n, bits) = parse_acl(&v.buf[b..])?;
    fit("ACL", size, bits, format!("{n} access entries that fill its {size} bytes, each with a valid SID"))
}

fn security_descriptor(v: &View, b: usize) -> Option<Fit> {
    let control = v.u16(b + 2)?;
    // Self-relative: offsets rather than pointers.
    need!(v.u16(b)? == 1 && control & 0x8000 != 0);
    let at = |i: usize| v.u32(b + 4 + i * 4).map(|o| o as usize);
    let offs = [at(0)?, at(1)?, at(2)?, at(3)?];
    need!(offs.iter().all(|&o| o == 0 || (20..0x1_0000).contains(&o)) && offs != [0; 4]);
    let (mut bits, mut owner) = (20.0, String::new());
    for (i, &o) in offs.iter().enumerate().filter(|(_, o)| **o > 0) {
        let part = v.buf.get(b + o..)?;
        if i < 2 {
            let s = parse_sid(part)?;
            bits += s.bits;
            if i == 0 {
                owner = format!(", owned by {}{}", s.text, who(&s.text));
            }
        } else {
            bits += match parse_acl(part) {
                Some(a) => a.2,
                // No entries: nobody has access.
                None if part.get(..8).is_some_and(|p| matches!(p[0], 2 | 4) && p[1] == 0 && p[2..8] == [8, 0, 0, 0, 0, 0]) => 20.0,
                None => return None,
            };
        }
    }
    fit("SECURITY_DESCRIPTOR_RELATIVE", 20, bits, format!("Its offsets lead to valid SIDs and access lists{owner}"))
}

/// `.?AVFoo@ns@@` as `ns::Foo`. Templates stay as they are.
fn class_name(raw: &str) -> String {
    let body = raw.get(4..).unwrap_or(raw);
    match body.strip_suffix("@@") {
        Some(b) if !b.contains(['?', '$']) => b.rsplit('@').collect::<Vec<_>>().join("::"),
        _ => raw.into(),
    }
}

/// Class name in the `TypeDescriptor` at a file offset.
fn descriptor_name(space: &Space, at: u64) -> Option<(String, usize)> {
    let t = space.peek(at + 2 * space.ptr as u64, 1024);
    need!(t.starts_with(b".?A") && matches!(t.get(3)?, b'V' | b'U' | b'T' | b'W'));
    let n = t.iter().position(|&c| c == 0)?;
    let raw = std::str::from_utf8(&t[..n]).ok().filter(|s| s.chars().all(|c| c.is_ascii_graphic() || c == ' '))?;
    Some((class_name(raw), n))
}

/// The class a `_RTTICompleteObjectLocator` at an address belongs to.
pub fn locator(space: &Space, va: u64) -> Option<String> {
    let image = space.image?;
    let at = image.va_to_offset(va)?;
    let f = |i: u64| space.u32_at(at + i * 4);
    need!(f(1)? < 0x10_0000 && f(2)? < 0x10_0000);
    if space.ptr == 8 {
        // It records its own place, which gives the image base too.
        need!(f(0)? == 1);
        let base = va.checked_sub(f(5)? as u64)?;
        need!(base & 0xFFFF == 0 && (space.dump || base == image.base));
        descriptor_name(space, image.va_to_offset(base.wrapping_add(f(3)? as u64))?).map(|d| d.0)
    } else {
        need!(f(0)? == 0);
        let hierarchy = image.va_to_offset(f(4)? as u64)?;
        need!(space.u32_at(hierarchy)? == 0 && space.u32_at(hierarchy + 4)? <= 7);
        descriptor_name(space, image.va_to_offset(f(3)? as u64)?).map(|d| d.0)
    }
}

fn object_locator(v: &View, b: usize) -> Option<Fit> {
    need!(v.u32(b)? == v.w(0, 1) && v.u32(b + 4)? < 0x10_0000 && v.u32(b + 8)? < 0x10_0000 && v.u32(b + 12)? > 0x1000);
    let name = locator(v.space, v.va_of(b)?)?;
    Some(Fit { name: format!("RTTI of {name}"), ..fit("_RTTICompleteObjectLocator", v.w(20, 24), 60.0, format!("Leads to the type name of class {name}"))? })
}

fn type_descriptor(v: &View, b: usize) -> Option<Fit> {
    let w = v.space.ptr;
    need!(v.bytes(b + 2 * w, 3)? == b".?A");
    need!(v.at(b)?.ok());
    let (name, n) = descriptor_name(v.space, v.start + b as u64)?;
    Some(Fit { name: format!("Type name of {name}"), ..fit("_TypeDescriptor", 2 * w + n + 1, 55.0, format!("A vtable pointer, then the decorated name of {name}"))? })
}

fn class_hierarchy(v: &View, b: usize) -> Option<Fit> {
    let n = v.u32(b + 8)?;
    need!(v.u32(b)? == 0 && v.u32(b + 4)? <= 7 && (1..=256).contains(&n));
    let image = v.space.image.filter(|_| v.va.is_some() && !v.space.dump)?;
    let to = |x: u32| image.va_to_offset(if v.space.ptr == 8 { image.base.wrapping_add(x as u64) } else { x as u64 });
    // The first base class is the class itself.
    let first = to(v.space.u32_at(to(v.u32(b + 12)?)?)?)?;
    let (name, _) = descriptor_name(v.space, to(v.space.u32_at(first)?)?)?;
    need!(v.space.u32_at(first + 4)? == n - 1);
    Some(Fit { name: format!("Base classes of {name}"), ..fit("_RTTIClassHierarchyDescriptor", 16, 60.0, format!("Lists {n} classes, the first being {name} itself"))? })
}

fn func_info(v: &View, b: usize) -> Option<Fit> {
    // The top bits of the magic number are flags.
    need!((0x1993_0520..=0x1993_0522).contains(&(v.u32(b)? & 0x1FFF_FFFF)));
    let rva = |x: u32| v.space.ptr == 4 || x < 0x4000_0000;
    let f = |i: usize| v.u32(b + i * 4);
    let (states, tries, ips) = (f(1)?, f(3)?, f(5)?);
    // Each try block takes two states or more.
    need!(states < 0x1_0000 && tries <= states / 2 && ips < 0x10_0000);
    let image = v.space.image.filter(|_| !v.space.dump);
    let ok = |n: u32, p: u32| match image {
        Some(i) => n == 0 || matches!(v.space.look(if v.space.ptr == 8 { i.base.wrapping_add(p as u64) } else { p as u64 }), Look::In(..)),
        None => (n == 0 && p == 0) || (n > 0 && p != 0 && rva(p)),
    };
    need!(ok(states, f(2)?) && ok(tries, f(4)?) && ok(ips, f(6)?));
    fit("FuncInfo", v.w(36, 40), 55.0, format!("C++ exception data: {states} unwind states and {tries} try blocks"))
}
