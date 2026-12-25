use super::super::{Input, Insight, Suggestion};
use crate::{
    core::buffer::Snapshot,
    re::{
        image::{self, Arch, Image, Symbol},
        template,
    },
};
use std::{ops::Range, sync::Arc};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 >> 11
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

fn at(snap: &Snapshot, image: Option<&Arc<Image>>, cursor: u64, selection: Option<Range<u64>>, le: bool) -> Vec<Insight> {
    let v = super::detect(&Input { snap, image, model: None, cursor, selection, little_endian: le, arch: Arch::X64, known: None });
    for i in &v {
        assert!((0.0..=1.0).contains(&i.confidence) && !i.title.is_empty() && !i.title.contains('!') || i.title.contains('"'), "{i:?}");
        if let Some((_, Suggestion::Template { base, source })) = &i.action {
            let t = template::parse(source).unwrap_or_else(|e| panic!("{e}\n{source}"));
            template::apply(&t, snap, *base, !le).unwrap_or_else(|e| panic!("{e}\n{source}"));
        }
    }
    v
}

fn look(data: &[u8], cursor: u64) -> Vec<Insight> {
    at(&Snapshot::from_vec(data.to_vec()), None, cursor, None, true)
}

fn get<'a>(v: &'a [Insight], id: &str) -> &'a Insight {
    v.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no {id} in {v:#?}"))
}

/// Records of a counter, a small enum, padding, a float and a name.
fn table(rows: usize, r: &mut Rng) -> Vec<u8> {
    let mut d = vec![];
    for i in 0..rows as u32 {
        d.extend((i + 100).to_le_bytes());
        d.extend((r.next() as u32 % 4).to_le_bytes());
        d.extend([0; 4]);
        d.extend((1.0 + (r.next() % 1000) as f32 / 77.0).to_le_bytes());
        let name = ["alpha", "beta", "gamma", "delta", "omega"][r.next() as usize % 5];
        d.extend(name.as_bytes());
        d.resize(d.len().next_multiple_of(4), 0);
        d.resize((i as usize + 1) * 28, 0);
    }
    d
}

#[test]
fn records_with_typed_columns() {
    let mut r = Rng(7);
    let mut d = r.bytes(612);
    let t = table(60, &mut r);
    d.extend(&t);
    d.extend(r.bytes(700));
    for c in [612 + 28 * 20, 612 + 28 * 31 + 13] {
        let v = look(&d, c);
        let i = get(&v, "layout.records");
        assert_eq!(i.title, "28-byte records");
        let (_, Suggestion::Template { base, source }) = i.action.as_ref().unwrap() else { panic!("{i:?}") };
        assert_eq!(*base, 612, "{source}");
        for f in ["u32 index_00;", "u32 kind_04;", "u8 pad_08[4];", "f32 value_0C;", "char text_10[12];"] {
            assert!(source.contains(f), "{f} missing in {source}");
        }
    }
}

#[test]
fn stride_is_not_a_multiple() {
    let mut r = Rng(3);
    for stride in [5usize, 12, 20, 24, 36, 48, 100] {
        let fixed = r.bytes(stride);
        let d: Vec<u8> = (0..2400).map(|i| if i % stride < stride / 2 { fixed[i % stride] } else { r.next() as u8 }).collect();
        assert_eq!(super::records::stride_of(&d), Some(stride));
    }
}

#[test]
fn columns_when_the_view_can_show_them() {
    let mut r = Rng(5);
    let mut d = r.bytes(480);
    for i in 0..80u32 {
        d.extend((0x4000 + i * 3).to_le_bytes());
        d.extend([1, 0, 0, 0, 0xFF, 0xFF, 0, 0]);
        d.extend(r.bytes(4));
        d.extend([0, 0, 0, 0, 9, 0, 0, 0]);
    }
    let v = look(&d, 480 + 24 * 30);
    assert_eq!(get(&v, "layout.records").action.as_ref().unwrap().1, Suggestion::Columns(24));
}

#[test]
fn quiet_on_nothing_and_noise() {
    let mut r = Rng(11);
    for d in [vec![], vec![0; 1], vec![0; 9000], vec![0xCC; 9000]] {
        for c in [0, 1, d.len() as u64 / 2, d.len() as u64, u64::MAX] {
            assert!(look(&d, c).is_empty());
        }
    }
    let snap = Snapshot::from_vec(r.bytes(200_000));
    let hits = (0..3000).filter(|_| !at(&snap, None, r.next() % 200_000, None, true).is_empty()).count();
    assert!(hits <= 6, "{hits} claims about random bytes");
    // Plain and UTF-16 text say enough by themselves.
    let text = "The quick brown fox jumps over the lazy dog, then it rests a while.\n".repeat(80);
    let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    for d in [text.as_bytes(), &wide] {
        for _ in 0..200 {
            let v = look(d, r.next() % d.len() as u64);
            assert!(v.is_empty(), "{v:?}");
        }
    }
}

#[test]
fn never_panics() {
    let mut r = Rng(99);
    let own = image::tests::own_binary();
    let img = image::parse(&own).map(Arc::new);
    for round in 0..3000 {
        let n = r.next() as usize % 300;
        let mut d = r.bytes(n);
        // Plenty of zeroes, small numbers and text reach the deeper paths.
        for b in d.iter_mut() {
            *b = match round % 4 {
                0 => *b & 3,
                1 => *b % 5 * 24,
                2 if *b > 60 => 0,
                _ => *b,
            };
        }
        let snap = Snapshot::from_vec(d);
        let (a, b) = (r.next() % 320, r.next() % 320);
        for le in [true, false] {
            // The image does not match the data at all, as after a large deletion.
            for i in [None, img.as_ref()] {
                super::detect(&Input { snap: &snap, image: i, model: None, cursor: a, selection: Some(a.min(b)..a.max(b)), little_endian: le, arch: Arch::X86, known: None });
                super::detect(&Input { snap: &snap, image: i, model: None, cursor: b, selection: None, little_endian: le, arch: Arch::X86, known: None });
            }
        }
    }
}

#[test]
fn prefixed_strings() {
    let mut d = vec![0xFF; 9];
    d.extend(14u32.to_le_bytes());
    d.extend(b"C:\\Temp\\a1.log\xFE\x01");
    for c in [9, 11, 13, 20, 26] {
        let v = look(&d, c);
        let i = get(&v, "layout.string");
        assert_eq!(i.title, "Length-prefixed string, 14 characters");
        assert_eq!(i.action.as_ref().unwrap().1, Suggestion::Select(13..27));
    }
    // Off by one explains nothing.
    d[9] = 13;
    assert!(look(&d, 9).is_empty());

    let mut wide = vec![0xEE, 0xEE, 6, 0];
    wide.extend("Widget".encode_utf16().flat_map(u16::to_le_bytes));
    wide.extend([0xEE; 6]);
    assert_eq!(get(&look(&wide, 8), "layout.string").title, "Length-prefixed UTF-16 string, 6 characters");
}

#[test]
fn runs_of_prefixed_strings() {
    let words = ["session", "id", "user", "expires_at", "token", "refresh", "ok"];
    for kind in ["u8", "le u16", "be u16", "be u32"] {
        let mut d = vec![0xEE; 7];
        for w in words {
            let n = w.len() as u32;
            match kind {
                "u8" => d.push(n as u8),
                "le u16" => d.extend((n as u16).to_le_bytes()),
                "be u16" => d.extend((n as u16).to_be_bytes()),
                _ => d.extend(n.to_be_bytes()),
            }
            d.extend(w.as_bytes());
        }
        d.extend([0xEE; 7]);
        for c in [7, 12, 30] {
            let v = look(&d, c);
            assert!(!v.is_empty(), "{kind} at {c}");
            let i = get(&v, "layout.strings");
            assert_eq!(i.title, "7 length-prefixed strings", "{kind}");
            let (_, Suggestion::Template { base, source }) = i.action.as_ref().unwrap() else { panic!() };
            assert!(*base == 7 && source.contains(kind), "{base} {source}");
        }
    }
}

#[test]
fn blocks_that_chain_to_the_end() {
    let mut r = Rng(21);
    let mut d = b"HEAD\0\0\0\0".to_vec();
    let mut starts = vec![];
    for (tag, n) in [(b"fmt ", 18u32), (b"LIST", 40), (b"data", 90)] {
        starts.push(d.len() as u64);
        d.extend(tag);
        d.extend(n.to_le_bytes());
        d.extend(r.bytes(n as usize));
    }
    let v = look(&d, starts[0] + 5);
    let i = get(&v, "layout.block");
    assert_eq!((i.title.as_str(), &i.action.as_ref().unwrap().1), ("Chunk \"fmt \", 26 bytes", &Suggestion::Goto(starts[1])));
    d.push(1);
    assert!(look(&d, starts[0]).iter().all(|i| i.id != "layout.block"));
}

#[test]
fn offsets_that_prove_themselves() {
    let mut r = Rng(31);
    let mut d = r.bytes(64);
    d.extend(200u32.to_le_bytes());
    d.extend(300u32.to_le_bytes());
    d.extend(r.bytes(428));
    assert_eq!(d.len(), 500);
    for c in [64, 69] {
        let v = look(&d, c);
        assert_eq!(get(&v, "layout.offset").action.as_ref().unwrap().1, Suggestion::Goto(200));
    }
    d.push(0);
    assert!(look(&d, 64).is_empty());
    d[200..208].copy_from_slice(b"\x89PNG\r\n\x1A\n");
    assert_eq!(get(&look(&d, 64), "layout.offset").title, "Offset of a PNG image");
}

#[test]
fn float_arrays() {
    for le in [true, false] {
        let mut d = vec![0xEE; 16];
        for i in 0..40 {
            let v = (i as f32 * 0.37).sin() * 12.5;
            d.extend(if le { v.to_le_bytes() } else { v.to_be_bytes() });
        }
        d.extend([0xEE; 16]);
        let v = look(&d, 16 + 41);
        let i = get(&v, "layout.floats");
        assert!(i.title.ends_with("40 values") || i.title.ends_with("39 values"), "{}", i.title);
        assert_eq!(i.title.starts_with("Big-endian"), !le);
    }
    let mut d = vec![0xEE; 16];
    (0..12).for_each(|i| d.extend((i as f64 * 1.7 + 0.1).to_le_bytes()));
    assert_eq!(get(&look(&d, 40), "layout.floats").title, "F64 array, 12 values");
    // Small 16-bit pairs and byte ramps are not floats.
    let pairs: Vec<u8> = (0..60u16).flat_map(|i| [0x4000 + i * 3, i]).flat_map(u16::to_be_bytes).collect();
    assert!(look(&pairs, 80).iter().all(|i| i.id != "layout.floats"));
}

#[test]
fn ascending_and_offset_tables() {
    let mut r = Rng(41);
    let (mut d, mut v) = (vec![0xFF; 8], 0x120u32);
    for _ in 0..50 {
        v += 1 + r.next() as u32 % 90;
        d.extend(v.to_le_bytes());
    }
    d.extend([0; 8]);
    assert_eq!(get(&look(&d, 8 + 61), "layout.ascending").title, "Ascending u32 table, 50 entries");

    let names = ["open", "close", "read_all", "write", "seek", "tell", "flush", "stat", "rename", "unlink", "mkdir", "rmdir"];
    let mut at = 12 * 4;
    let mut d: Vec<u8> = vec![];
    for n in names {
        d.extend((at as u32).to_le_bytes());
        at += n.len() + 1;
    }
    let read_all = 48 + 5 + 6;
    for n in names {
        d.extend(n.as_bytes());
        d.push(0);
    }
    let v = look(&d, 9);
    let i = get(&v, "layout.offsets");
    assert_eq!((i.title.as_str(), &i.action.as_ref().unwrap().1), ("12 offsets to strings", &Suggestion::Goto(read_all)));
}

#[test]
fn byte_order_hint() {
    let mut r = Rng(51);
    let d: Vec<u8> = (0..200).flat_map(|_| ((r.next() % 900) as u32).to_be_bytes()).collect();
    let snap = Snapshot::from_vec(d);
    assert_eq!(get(&at(&snap, None, 400, None, true), "layout.endian").title, "Big-endian data");
    assert!(at(&snap, None, 400, None, false).iter().all(|i| i.id != "layout.endian"));
}

#[test]
fn a_selection_limits_the_table() {
    let mut r = Rng(61);
    let d = table(60, &mut r);
    let snap = Snapshot::from_vec(d);
    let v = at(&snap, None, 28 * 10, Some(28 * 10..28 * 30), true);
    assert_eq!(get(&v, "layout.records").range, Some(280..840));
}

/// A minimal 64-bit image: code at 1000h, data at 2000h, both at the same file offsets.
fn synthetic(data: &[u8]) -> (Snapshot, Arc<Image>) {
    let mut img = image::parse(&image::tests::own_binary()).expect("a parseable test binary");
    let section = |name: &str, at: u64, exec| image::Section { name: name.into(), offset: at, size: 0x1000, va: 0x1_4000_0000 + at, vsize: 0x1000, read: true, write: false, exec };
    (img.format, img.arch, img.base) = ("PE32+", Arch::X64, 0x1_4000_0000);
    img.sections = vec![section(".text", 0x1000, true), section(".rdata", 0x2000, false)];
    (img.symbols, img.names, img.regions, img.programs, img.relocated) = (vec![], vec![], vec![], vec![], None);
    let mut file = vec![0; 0x3000];
    file[0x1000..0x2000].fill(0xC3);
    file[0x2000..0x2000 + data.len()].copy_from_slice(data);
    (Snapshot::from_vec(file), Arc::new(img))
}

#[test]
fn pointers_vtables_and_slices() {
    const BASE: u64 = 0x1_4000_0000;
    let mut d = vec![0u8; 0x300];
    let mut put = |at: usize, b: &[u8]| d[at..at + b.len()].copy_from_slice(b);
    // Locator, vtable of four, type descriptor.
    put(0x18, &(BASE + 0x2100).to_le_bytes());
    for i in 0..4 {
        put(0x20 + 8 * i, &(BASE + 0x1010 + 0x20 * i as u64).to_le_bytes());
    }
    for (i, v) in [1u32, 0, 0, 0x2200, 0, 0x2100].into_iter().enumerate() {
        put(0x100 + 4 * i, &v.to_le_bytes());
    }
    put(0x210, b".?AVSocket@net@@\0");
    put(0x80, &(BASE + 0x2280).to_le_bytes());
    put(0x88, &5u64.to_le_bytes());
    put(0x280, b"hellothere\0");
    let (snap, img) = synthetic(&d);
    let see = |c: u64| at(&snap, Some(&img), 0x2000 + c, None, true);
    let v = see(0x2B);
    let i = get(&v, "layout.vtable");
    assert_eq!((i.title.as_str(), i.range.clone()), ("vtable for net::Socket", Some(0x2020..0x2040)));
    assert_eq!(i.action.as_ref().unwrap().1, Suggestion::Goto(0x1030));
    assert_eq!(get(&see(0x80), "layout.pointer").title, "String slice \"hello\"");
    assert_eq!(get(&see(0x18), "layout.pointer").action.as_ref().unwrap().1, Suggestion::Goto(0x2100));
    assert!(see(0x60).is_empty());
}

#[test]
fn relative_jump_table() {
    let mut d = vec![0u8; 0x100];
    for i in 0..8u32 {
        // Relative to the table at 2040h.
        let target = 0x1100 + i * 0x25;
        d[0x40 + 4 * i as usize..][..4].copy_from_slice(&target.wrapping_sub(0x2040).to_le_bytes());
    }
    let (snap, img) = synthetic(&d);
    // Nothing refers to it yet.
    assert!(at(&snap, Some(&img), 0x2040 + 9, None, true).iter().all(|i| i.id != "layout.jumptable"));
    let mut file = snap.all().into_owned();
    // lea rcx, [rip + table]
    file[0x10F0..0x10F3].copy_from_slice(&[0x48, 0x8D, 0x0D]);
    file[0x10F3..0x10F7].copy_from_slice(&(0x2040u32 - 0x10F7).to_le_bytes());
    let snap = Snapshot::from_vec(file);
    let v = at(&snap, Some(&img), 0x2040 + 9, None, true);
    let i = get(&v, "layout.jumptable");
    assert_eq!((i.title.as_str(), i.range.clone()), ("Jump table, 8 entries", Some(0x2040..0x2060)));
    assert_eq!(i.action.as_ref().unwrap().1, Suggestion::Goto(0x1100 + 2 * 0x25));
}

/// Claims about real code should be rare, and pointers must agree with the relocation table.
#[test]
#[cfg(windows)]
fn real_binaries() {
    let mut r = Rng(71);
    for name in ["kernel32.dll", "oleaut32.dll"] {
        let Ok(d) = std::fs::read(format!("C:/Windows/System32/{name}")) else { continue };
        let img = Arc::new(image::parse(&d).unwrap());
        let text = img.sections.iter().find(|s| s.name == ".text").unwrap().range();
        let pdata = img.sections.iter().find(|s| s.name == ".pdata").unwrap().range();
        let snap = Snapshot::from_vec(d);
        let pick = |r: &mut Rng, s: &Range<u64>| s.start + r.next() % (s.end - s.start);
        let claims = (0..400).filter(|_| !at(&snap, Some(&img), pick(&mut r, &text), None, true).is_empty()).count();
        assert!(claims <= 20, "{name}: {claims} claims inside code");
        let known = (0..200).filter(|_| at(&snap, Some(&img), pick(&mut r, &(pdata.start..pdata.start + 1200)), None, true).iter().any(|i| i.id == "layout.unwind")).count();
        assert!(known >= 190, "{name}: {known} of 200 unwind entries");
    }
}

#[test]
fn letters_are_not_lengths() {
    // The space or line feed before a word says 32 or 10, and that many characters may follow.
    for (first, word) in [("Trace:", ' '), ("done.", '\n')] {
        let rest = "e".repeat(word as usize - 1);
        let text = format!("{first}{word}W{rest}");
        let mut d = vec![0xEE; 40];
        d.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        d.extend([0, 0, 0xEE, 0xEE]);
        for c in 40..d.len() as u64 {
            let v = look(&d, c);
            assert!(v.iter().all(|i| i.id != "layout.string"), "{first:?} at {c}: {v:?}");
        }
    }
    // The first letter after a terminator is no length either.
    let mut d: Vec<u8> = "before\0 ".encode_utf16().chain("n".repeat(32).encode_utf16()).flat_map(u16::to_le_bytes).collect();
    d.extend([0xEE; 6]);
    assert!((0..d.len() as u64).all(|c| look(&d, c).iter().all(|i| i.id != "layout.string")));
}

/// 28-byte records that no window covers whole.
fn long_table(rows: u32, r: &mut Rng) -> Vec<u8> {
    let mut d = vec![0; 0x40];
    d[..4].copy_from_slice(b"HDR1");
    for i in 0..rows {
        d.extend(i.to_le_bytes());
        d.extend((1 + r.next() as u32 % 3).to_le_bytes());
        d.extend((r.next() as u32).to_le_bytes());
        d.extend((r.next() as u32 % 5000).to_le_bytes());
        d.extend([0, 0, 0, 0, 0xFF, 0xFF, 0, 0, 7, 0, 0, 0]);
    }
    d
}

#[test]
fn records_start_in_the_same_place_from_everywhere() {
    let d = long_table(3000, &mut Rng(77));
    for c in (0x5B8..0x5D4).chain(0x6DA0..0x6DBC).chain(0x12000..0x12004) {
        let v = look(&d, c);
        let i = get(&v, "layout.records");
        assert_eq!((i.title.as_str(), i.range.as_ref().unwrap().start), ("28-byte records", 0x40), "at {c:X}: {i:?}");
        if let Some((_, Suggestion::Template { base, .. })) = &i.action {
            assert_eq!((base - 0x40) % 28, 0, "at {c:X}: {i:?}");
        }
    }
}

#[test]
fn sound_is_not_a_table() {
    // One channel climbs through zero while the other swings slowly.
    let d: Vec<u8> = (0..900).flat_map(|i| {
        let t = i as f32 / 140.0;
        [(t * 3.1).cos() * 900.0, t.sin() * 9000.0]
    }).flat_map(|v| (v as i16).to_le_bytes()).collect();
    for c in (0..d.len() as u64).step_by(6) {
        let v = look(&d, c);
        assert!(v.iter().all(|i| i.id != "layout.ascending"), "{c}: {v:?}");
    }
    // Sorted hashes have steps as large.
    let mut r = Rng(83);
    let mut v: Vec<u32> = (0..200).map(|_| (r.next() >> 5) as u32).collect();
    v.sort_unstable();
    let d: Vec<u8> = v.into_iter().flat_map(u32::to_le_bytes).collect();
    assert_eq!(get(&look(&d, 402), "layout.ascending").title, "Ascending u32 table, 200 entries");
}

#[test]
fn bitmap_masks_have_no_byte_order() {
    // Rows of a mouse pointer 64 pixels wide, whose right half has 11 pixels at most.
    let shape = [0x1u32, 0x401, 0x603, 0x703, 0x787, 0x7C7, 0x7EF, 0x7FF, 0x7FF, 0x7FF, 0x7FE, 0x7FC, 0x7F8, 0x7F0, 0x7E0, 0x7C0, 0x780, 0x700, 0x600, 0x400];
    let d: Vec<u8> = (0..240u32).flat_map(|i| [shape[i as usize % 20], 0xF000_0800 | 0x0104_0000 << (i % 7)]).flat_map(u32::to_be_bytes).collect();
    for c in (0..d.len() as u64).step_by(12) {
        let v = look(&d, c);
        assert!(v.iter().all(|i| i.id != "layout.endian"), "{c}: {v:?}");
    }
}

#[test]
fn small_numbers_do_not_chain() {
    // Sizes that lead to each other and to the end, as they do in some code tables.
    let mut d = vec![];
    for n in [12u32, 24, 16, 20, 12, 28] {
        d.extend(n.to_le_bytes());
        d.extend((1..=(n - 4) as u8).map(|i| i.wrapping_mul(37)));
    }
    assert!(look(&d, 0).iter().all(|i| i.id != "layout.block"));
    // Inside a loaded section even a longer chain proves nothing.
    let mut r = Rng(87);
    let mut d = vec![];
    while d.len() < 0x1000 - 64 {
        let n = 16 + r.next() as usize % 9 * 4;
        d.extend((n as u32).to_le_bytes());
        d.extend(r.bytes(n - 4));
    }
    let left = 0x1000 - d.len();
    d.extend((left as u32).to_le_bytes());
    d.extend(r.bytes(left - 4));
    let (snap, img) = synthetic(&d);
    assert!(at(&snap, Some(&img), 0x2000, None, true).iter().all(|i| i.id != "layout.block"));
}

#[test]
fn blocks_with_a_tag_and_their_full_size() {
    let mut r = Rng(89);
    let mut d = vec![0xEE; 8];
    for n in [40u32, 164, 72, 656] {
        d.extend(b"TEMP");
        d.extend(n.to_le_bytes());
        d.extend(r.bytes(n as usize - 8));
    }
    assert_eq!(get(&look(&d, 8), "layout.block").title, "Chunk \"TEMP\", 40 bytes");
}

#[test]
fn byte_order_of_a_slowly_rising_table() {
    // Small steps carry into the high byte now and then.
    let (mut r, mut v) = (Rng(91), 0u16);
    let mut d = vec![];
    for _ in 0..101 {
        d.extend(v.to_be_bytes());
        v += 2 + r.next() as u16 % 7;
    }
    d.extend([0; 40]);
    for c in 0..202 {
        assert_eq!(get(&look(&d, c), "layout.ascending").title, "Ascending big-endian u16 table, 101 entries", "at {c}");
    }
}

const BASE: u64 = 0x1_4000_0000;

/// `synthetic` with PE headers that name these data directories.
fn headed(data: &[u8], directories: &[(usize, u32, u32)], edit: impl Fn(&mut [u8], &mut Image)) -> (Snapshot, Arc<Image>) {
    let (snap, img) = synthetic(data);
    let (mut file, mut img) = (snap.all().into_owned(), (*img).clone());
    file[0x3C] = 0x80;
    for &(n, rva, size) in directories {
        let at = 0x80 + 24 + 112 + n * 8;
        file[at..at + 4].copy_from_slice(&rva.to_le_bytes());
        file[at + 4..at + 8].copy_from_slice(&size.to_le_bytes());
    }
    edit(&mut file, &mut img);
    (Snapshot::from_vec(file), Arc::new(img))
}

fn words(d: &mut [u8], at: usize, v: &[u32]) {
    v.iter().enumerate().for_each(|(i, v)| d[at + 4 * i..][..4].copy_from_slice(&v.to_le_bytes()));
}

#[test]
fn a_vtable_ends_with_its_class() {
    // Every class is followed by twelve functions that belong to something else.
    for (class, own) in [(".?AVtype_info@@", 1), (".?AVbad_array_new_length@std@@", 2), (".?AVSocket@net@@", 13)] {
        let mut d = vec![0u8; 0x300];
        d[0x18..0x20].copy_from_slice(&(BASE + 0x2100).to_le_bytes());
        for i in 0..13 {
            d[0x20 + 8 * i..][..8].copy_from_slice(&(BASE + 0x1010 + 0x20 * i as u64).to_le_bytes());
        }
        words(&mut d, 0x100, &[1, 0, 0, 0x2200, 0, 0x2100]);
        d[0x210..0x210 + class.len()].copy_from_slice(class.as_bytes());
        let (snap, img) = synthetic(&d);
        for k in 0..13u64 {
            let v = at(&snap, Some(&img), 0x2020 + 8 * k, None, true);
            if k < own {
                assert_eq!(get(&v, "layout.vtable").range, Some(0x2020..0x2020 + 8 * own), "{class} entry {k}");
            } else {
                assert_eq!(get(&v, "layout.functions").range, Some(0x2020 + 8 * own..0x2088), "{class} entry {k}");
            }
        }
    }
}

#[test]
fn code_between_functions_is_not_named_after_them() {
    let mut d = vec![0u8; 0x100];
    d[0x20..0x28].copy_from_slice(&(BASE + 0x1010).to_le_bytes());
    d[0x40..0x48].copy_from_slice(&(BASE + 0x1090).to_le_bytes());
    // Unwind data knows 1000h..1040h, and nothing about what follows.
    words(&mut d, 0x80, &[0x1000, 0x1040, 0x2000, 0x1200, 0x1240, 0x2000]);
    let (snap, img) = headed(&d, &[(3, 0x2080, 24)], |_, img| {
        *img = img.with_symbols(vec![Symbol { name: "first".into(), va: BASE + 0x1000, ..Default::default() }]);
    });
    let near = |va: u64| img.locate(BASE + va).unwrap();
    assert!(near(0x1090).contains('+'), "{}", near(0x1090));
    let see = |c: u64| get(&at(&snap, Some(&img), 0x2000 + c, None, true), "layout.pointer").title.clone();
    assert_eq!(see(0x20), format!("Pointer to {}", near(0x1010)));
    assert_eq!(see(0x40), "Pointer to code at 140001090");
}

#[test]
fn guard_tables_are_told_apart() {
    let mut d = vec![0u8; 0x400];
    // The load configuration, then its three tables with a flag byte per entry.
    words(&mut d, 0, &[0x140]);
    for (field, table, count) in [(0x80, 0x2200u64, 3u64), (0xB0, 0x220F, 1), (0x108, 0x2214, 2)] {
        d[field..field + 8].copy_from_slice(&(BASE + table).to_le_bytes());
        d[field + 8..field + 16].copy_from_slice(&count.to_le_bytes());
    }
    words(&mut d, 0x90, &[0x1000_0500]);
    for (i, rva) in [0x1010u32, 0x1040, 0x1100, 0x1204, 0x1316, 0x1428].into_iter().enumerate() {
        words(&mut d, 0x200 + 5 * i, &[rva]);
    }
    let (snap, img) = headed(&d, &[(10, 0x2000, 0x140)], |_, _| {});
    let see = |c: u64| at(&snap, Some(&img), 0x2200 + c, None, true);
    for (c, title, detail) in [
        (6, "CFG call target ", "Entry 1 of 3 in the control flow guard table"),
        (15, "CFG long jump target ", "Entry 0 of 1 in the long jump table"),
        (29, "EH continuation target ", "Entry 1 of 2 in the EH continuation table"),
    ] {
        let v = see(c);
        let i = get(&v, "layout.guard");
        assert!(i.title.starts_with(title) && i.detail == detail, "{i:?}");
    }
    assert!(see(30).iter().all(|i| i.id != "layout.guard"));
}

#[test]
fn nothing_beyond_a_jump_table() {
    // Seven targets relative to the image among code, then padding.
    let (snap, img) = headed(&[], &[], |f, _| {
        words(f, 0x1400, &[0x1100, 0x1113, 0x1127, 0x1131, 0x1142, 0x1150, 0x1161]);
        f[0x141C..0x1420].fill(0xCC);
    });
    for c in 0x1400..0x141C {
        assert_eq!(get(&at(&snap, Some(&img), c, None, true), "layout.jumptable").range, Some(0x1400..0x141C), "at {c:X}");
    }
    for c in 0x141C..0x1424 {
        assert!(at(&snap, Some(&img), c, None, true).is_empty(), "at {c:X}");
    }
}

/// Four absolute addresses at 1400h, in 32-bit code. `lead` precedes every target.
fn addresses_in_code(lead: &[u8]) -> (Snapshot, Arc<Image>) {
    headed(&[], &[], |f, i| {
        (i.format, i.arch, i.base) = ("PE32", Arch::X86, 0x40_0000);
        i.sections.iter_mut().for_each(|s| s.va = 0x40_0000 + s.offset);
        for k in 0..4 {
            let to = 0x1100 + 0x20 * k;
            f[to - 1..to - 1 + lead.len()].copy_from_slice(lead);
            words(f, 0x1400 + 4 * k, &[0x40_0000 + to as u32]);
        }
    })
}

#[test]
fn function_pointers_among_32_bit_code() {
    // Padding and a prologue at every target, or the middle of a function.
    for (lead, id, title) in [(&[0xCC, 0x8B, 0xFF, 0x55, 0x8B, 0xEC][..], "layout.functions", "4 function pointers"), (&[0x90, 0x8B, 0x45, 0x08], "layout.jumptable", "Jump table, 4 entries")] {
        let (snap, img) = addresses_in_code(lead);
        assert_eq!(get(&at(&snap, Some(&img), 0x1406, None, true), id).title, title);
    }
}

#[test]
fn unwind_entries_in_an_executable_section() {
    // Old linkers put .pdata, and what it points to, into one section with the code.
    let entries: Vec<u32> = (0..40).flat_map(|i| [0x1000 + i * 16, 0x100C + i * 16, 0x1700 + i * 8]).collect();
    let (snap, img) = headed(&[], &[(3, 0x1400, 480)], |f, _| words(f, 0x1400, &entries));
    for c in (0x1400..0x15E0).step_by(5) {
        let v = at(&snap, Some(&img), c, None, true);
        let k = (c - 0x1400) / 12;
        assert_eq!((v.len(), v[0].id, v[0].range.clone()), (1, "layout.unwind", Some(0x1400 + 12 * k..0x140C + 12 * k)), "at {c:X}: {v:?}");
    }
}
