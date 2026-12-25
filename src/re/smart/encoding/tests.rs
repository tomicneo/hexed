use super::*;
use crate::re::{image, image::Arch, patch, patch::Op};

pub fn noise(n: usize, mut s: u64) -> Vec<u8> {
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 32) as u8
        })
        .collect()
}

#[test]
#[ignore = "measurement on System32"]
fn cost() {
    for f in ["ntdll.dll", "crypt32.dll", "bcryptprimitives.dll"] {
        let snap = Snapshot::from_vec(std::fs::read(format!("C:/Windows/System32/{f}")).unwrap());
        for (name, run) in FAMILIES {
            let mut t: Vec<_> = (0..4000u64)
                .map(|i| {
                    let c = i * 7919 * 31 % snap.len();
                    let ctx = Ctx { snap: &snap, focus: c..c + 1, selected: false, exec: false, mapped: false };
                    let ns = (0..3)
                        .map(|_| {
                            let t = std::time::Instant::now();
                            run(&ctx, &mut vec![]);
                            t.elapsed().as_nanos()
                        })
                        .min()
                        .unwrap();
                    if ns > 1_000_000 {
                        println!("slow {name} {c:X}");
                    }
                    ns
                })
                .collect();
            t.sort();
            for w in [2048u64, 40_000, 200_000] {
                let mut t: Vec<_> = (0..200u64)
                    .map(|i| {
                        let c = i * 7919 * 31 % (snap.len() - w);
                        let ctx = Ctx { snap: &snap, focus: c..c + w, selected: true, exec: false, mapped: false };
                        let t = std::time::Instant::now();
                        run(&ctx, &mut vec![]);
                        t.elapsed().as_nanos()
                    })
                    .collect();
                t.sort();
                println!("{f:22} {name:10} {w:6} selected: median {:6} p90 {:6} max {:7} ns", t[100], t[180], t[199]);
            }
            println!("{f:22} {name:10} median {:6} p90 {:6} p99 {:6} max {:7} ns", t[2000], t[3600], t[3960], t[3999]);
        }
    }
}

/// Bits per character of real strings against length, to place the thresholds.
#[test]
#[ignore = "measurement on System32"]
fn text_quality() {
    let mut by = std::collections::BTreeMap::<usize, Vec<f32>>::new();
    for f in ["ntdll.dll", "crypt32.dll", "curl.exe", "wininet.dll", "msi.dll"] {
        let snap = Snapshot::from_vec(std::fs::read(format!("C:/Windows/System32/{f}")).unwrap());
        for h in crate::re::strings::extract(&snap, 12, &Default::default()).iter().filter(|h| h.wide) {
            by.entry((h.text.len() / 8).min(8) * 8).or_default().push(text::bits(h.text.as_bytes()));
        }
    }
    for (n, mut v) in by {
        v.sort_by(f32::total_cmp);
        let q = |p: usize| v[v.len() * p / 100];
        println!("{n:3}+ chars: n {:5} p10 {:.2} median {:.2} p90 {:.2} p95 {:.2}", v.len(), q(10), q(50), q(90), q(95));
    }
}

fn ask_in(snap: &Snapshot, cursor: u64, selection: Option<Range<u64>>) -> Vec<Insight> {
    detect(&Input { snap, image: None, model: None, cursor, selection, little_endian: true, arch: Arch::X64, known: None })
}

fn ask(data: &[u8], cursor: u64, selection: Option<Range<u64>>) -> Vec<Insight> {
    ask_in(&Snapshot::from_vec(data.to_vec()), cursor, selection)
}

/// The insight of family `id`, which must be the best one.
#[track_caller]
fn top(data: &[u8], cursor: u64, selection: Option<Range<u64>>, id: &str) -> Insight {
    let v = ask(data, cursor, selection);
    assert_eq!(v.first().map(|i| i.id), Some(id), "{v:?}");
    v.into_iter().next().unwrap()
}

/// `data` between two stretches of noise, and where it starts.
fn planted(data: &[u8]) -> (Vec<u8>, u64) {
    let mut v = noise(700, 5);
    v.extend(data);
    v.extend(noise(900, 6));
    (v, 700)
}

fn encoded(plain: &[u8], op: Op, key: &[u8]) -> Vec<u8> {
    let mut v = plain.to_vec();
    patch::apply(&mut v, op, key);
    v
}

/// What the suggested action turns its range into.
fn undone(data: &[u8], i: &Insight) -> Vec<u8> {
    let Some((_, Suggestion::Decode { range, op, key })) = &i.action else { panic!("{i:?}") };
    encoded(&data[range.start as usize..range.end as usize], *op, key)
}

const PLAIN: &[u8] = b"C:\\Windows\\System32\\cmd.exe /c start http://update.example.com/gate.php?id=%s";
const LONG: &[u8] = b"The service could not be started because the configuration file is missing. Check that the path is correct and \
that the current user has permission to read it, then try the operation again. Contact your administrator if the problem persists.";

#[test]
fn one_byte_ciphers() {
    let inverse: [(Op, Vec<u8>, &str); 6] = [
        (Op::Xor, vec![0x5A], "XOR key 5A"),
        (Op::Xor, vec![0x07], "XOR key 07"),
        (Op::Not, vec![], "Inverted bits"),
        (Op::Add, vec![0x35], "Added 35 to each byte"),
        (Op::Rol, vec![3], "Bits rotated right by 5"),
        (Op::Xor, (0..=255).map(|i: u8| i.wrapping_add(0x90)).collect(), "XOR key 90, +1 per byte"),
    ];
    for (op, key, title) in inverse {
        let (d, at) = planted(&encoded(PLAIN, op, &key));
        for cursor in [at, at + 30, at + PLAIN.len() as u64 - 1] {
            println!("{title} at +{}", cursor - at);
            let i = top(&d, cursor, None, "xor");
            assert_eq!(i.title, title);
            let r = i.range.clone().unwrap();
            assert!(r.start.abs_diff(at) < 4 && r.end.abs_diff(at + PLAIN.len() as u64) < 4, "{i:?}");
            assert!(undone(&d, &i).windows(20).any(|w| w == &PLAIN[10..30]), "{i:?}");
        }
        let i = top(&d, 0, Some(at..at + PLAIN.len() as u64), "xor");
        assert_eq!(undone(&d, &i), PLAIN);
    }
}

#[test]
fn repeating_keys() {
    for key in [&b"\xA7\x1C"[..], b"\x13\x9F\x42\xE0", b"s3cr3t", b"\x81\x22\xF3\x04\x95\xB6\x67\xD8"] {
        let (d, at) = planted(&encoded(LONG, Op::Xor, key));
        for cursor in [at + 3, at + 120, at + LONG.len() as u64 - 2] {
            let i = top(&d, cursor, None, "xor");
            assert!(undone(&d, &i).windows(80).any(|w| w == &LONG[60..140]), "{i:?}");
        }
        let i = top(&d, 0, Some(at..at + LONG.len() as u64), "xor");
        assert_eq!(undone(&d, &i), LONG);
    }
    let (d, at) = planted(&encoded(LONG, Op::Xor, b"s3cr3t"));
    assert_eq!(top(&d, 0, Some(at..at + LONG.len() as u64), "xor").title, "XOR key \"s3cr3t\"");
}

#[test]
fn utf16_under_xor() {
    let wide: Vec<u8> = PLAIN.iter().flat_map(|&c| [c, 0]).collect();
    let (d, at) = planted(&encoded(&wide, Op::Xor, &[0x3C]));
    for cursor in [at, at + 41, at + 100] {
        let i = top(&d, cursor, None, "xor");
        assert_eq!(i.title, "XOR key 3C");
        assert!(undone(&d, &i).windows(40).any(|w| w == &wide[20..60]));
    }
    assert_eq!(top(&d, 0, Some(at..at + wide.len() as u64), "xor").title, "XOR key 3C");
}

#[test]
fn key_visible_in_padding() {
    let key = [0xDE, 0xC0, 0x37, 0x81];
    // An executable under a key, from its header and from deeper inside.
    let exe = image::tests::own_binary();
    let mut d = noise(777, 3);
    d.extend(encoded(&exe[..40_000], Op::Xor, &key));
    let i = top(&d, 777 + 0x30, None, "xor");
    assert!(i.title.contains("PE executable"), "{i:?}");
    assert_eq!(i.range.as_ref().unwrap().start, 777);
    assert_eq!(undone(&d, &i)[..1000], exe[..1000]);
    // A configuration block of fixed-size fields.
    let mut plain = vec![0; 256];
    plain[..46].copy_from_slice(b"https://panel.example.org/connect/register.php");
    plain[128..141].copy_from_slice(b"Administrator");
    let (d, at) = planted(&encoded(&plain, Op::Xor, &key));
    let i = top(&d, at + 90, None, "xor");
    assert!(i.title.ends_with("visible in the zero padding"), "{i:?}");
    assert!(undone(&d, &i).windows(30).any(|w| w == &plain[10..40]));
}

fn base64(b: &[u8], url: bool) -> String {
    let set: Vec<char> = ('A'..='Z').chain('a'..='z').chain('0'..='9').chain(if url { ['-', '_'] } else { ['+', '/'] }).collect();
    let mut s = String::new();
    for c in b.chunks(3) {
        let v = (c[0] as usize) << 16 | (*c.get(1).unwrap_or(&0) as usize) << 8 | *c.get(2).unwrap_or(&0) as usize;
        for k in 0..=c.len() {
            s.push(set[v >> (18 - 6 * k) & 63]);
        }
        (c.len()..3).for_each(|_| s.push('='));
    }
    s
}

#[test]
fn base64_runs() {
    let s = base64(PLAIN, false);
    let doc = format!("\0\0config=\"{s}\";\0").into_bytes();
    let i = top(&doc, 40, None, "encoded-text");
    assert_eq!(i.title, "Base64 text");
    assert_eq!(i.range, Some(10..10 + s.len() as u64));
    assert_eq!(i.action.unwrap().1, Suggestion::Copy(String::from_utf8_lossy(PLAIN).into()));
    // UTF-16 in base64 in UTF-16, as PowerShell and .NET have it.
    let inner: Vec<u8> = b"Get-Process | Stop-Process".iter().flat_map(|&c| [c, 0]).collect();
    let outer: Vec<u8> = base64(&inner, false).bytes().flat_map(|c| [c, 0]).collect();
    let (d, at) = planted(&outer);
    assert_eq!(top(&d, at + 21, None, "encoded-text").title, "Base64 UTF-16 text");
    // Binary payloads.
    let exe = image::tests::own_binary();
    let s = [b" ", base64(&exe[..3000], false).as_bytes(), b" "].concat();
    assert_eq!(top(&s, 2000, None, "encoded-text").title, "Base64 of a PE executable");
    let s = [b" ", base64(&noise(50, 8), false).as_bytes(), b" "].concat();
    assert_eq!(top(&s, 20, None, "encoded-text").title, "Base64 data");
    let s = [b" ", base64(LONG, true).as_bytes(), b" "].concat();
    assert_eq!(top(&s, 20, None, "encoded-text").id, "encoded-text");
    // Line breaks.
    let s = base64(LONG, false).into_bytes().chunks(76).map(|l| [l, b"\r\n"].concat()).collect::<Vec<_>>().concat();
    let i = top(&s, 150, None, "encoded-text");
    assert_eq!(i.range, Some(0..s.len() as u64 - 2));
    // A signed script, from its first, a middle and its last line.
    let der = [&[0x30, 0x82, 0x02, 0x00, 0x06, 0x09][..], &noise(510, 3)].concat();
    let s = base64(&der, false).into_bytes().chunks(64).map(|l| [b"# ", l, b"\r\n"].concat()).collect::<Vec<_>>().concat();
    let s = [b"# SIG # Begin signature block\r\n", &s[..], b"# SIG # End signature block\r\n"].concat();
    for c in [50, 400, s.len() as u64 - 40] {
        let i = top(&s, c, None, "encoded-text");
        assert_eq!((i.title.as_str(), i.range.unwrap().start), ("Base64 of a DER structure", 33));
    }
}

#[test]
fn names_are_not_base64() {
    for s in ["GetSystemTimeAsFileTime", "api-ms-win-core-synch-l1-2-0", "SOFTWARE/Microsoft/Windows/CurrentVersion", "AAAAAAAAAAAAAAAAAAAAAAAA", "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789"] {
        let d = format!("\0{s}\0").into_bytes();
        assert!(ask(&d, 6, None).is_empty(), "{s}: {:?}", ask(&d, 6, None));
    }
}

#[test]
fn hex_text() {
    let hex: String = PLAIN.iter().map(|b| format!("{b:02x}")).collect();
    let d = format!("\0{hex}\0").into_bytes();
    assert_eq!(top(&d, 9, None, "encoded-text").title, "Hex text");
    let c: String = PLAIN.iter().map(|b| format!("0x{b:02X}, ")).collect();
    let i = top(format!("{{ {c}}}").as_bytes(), 42, None, "encoded-text");
    assert_eq!(i.action.unwrap().1, Suggestion::Copy(String::from_utf8_lossy(PLAIN).into()));
    let c: String = PLAIN.iter().map(|b| format!("\\x{b:02x}")).collect();
    assert_eq!(top(format!("\"{c}\"").as_bytes(), 42, None, "encoded-text").title, "Hex text");
    let digest = crate::core::stats::digests(&Snapshot::from_vec(LONG.to_vec()), 0..99, &Default::default()).hashes;
    for (name, h) in &digest[1..] {
        assert_eq!(top(format!("({h})").as_bytes(), 9, None, "hex-digest").title, format!("{}-sized hex digest", name));
    }
    assert!(ask(b"(00000000000000000000000000000000)", 9, None).is_empty());
    assert!(ask(b"lambda_157a003461e29e3145f20eef7e316f46>", 12, None).is_empty());
}

#[test]
fn ascii85() {
    // Python: base64.a85encode(b"Man is distinguished, not only by his reason", adobe=True)
    let d = b"stream\n<~9jqo^BlbD-BleB1DJ+*+F(f,q/0JhKF<GL>Cj@.4Gp$d7F!,L7@<6@)/0JDEF<G%<+EV:2F!,~>\n";
    let i = top(d, 30, None, "encoded-text");
    assert_eq!(i.title, "ASCII85 text");
    assert!(i.detail.contains("Man is distinguished"), "{i:?}");
}

#[test]
fn deflate_streams() {
    use miniz_oxide::deflate::{compress_to_vec, compress_to_vec_zlib};
    let body: Vec<u8> = LONG.iter().chain(&noise(300, 4)).chain(LONG).copied().collect();
    let z = compress_to_vec_zlib(&body, 6);
    let (d, at) = planted(&z);
    for cursor in [at, at + 1, at + 200] {
        let i = top(&d, cursor, None, "compressed");
        assert_eq!(i.range, Some(at..at + z.len() as u64));
        assert!(i.title.starts_with("zlib stream, ") && i.detail.contains("Adler-32 matches") && i.detail.contains("The service"), "{i:?}");
    }
    let raw = compress_to_vec(&body, 6);
    let mut gz = b"\x1F\x8B\x08\x08\0\0\0\0\0\x03notes.txt\0".to_vec();
    gz.extend(&raw);
    gz.extend(crc32fast::hash(&body).to_le_bytes());
    gz.extend((body.len() as u32).to_le_bytes());
    let (d, at) = planted(&gz);
    let i = top(&d, at, None, "compressed");
    assert_eq!(i.range, Some(at..at + gz.len() as u64));
    assert!(i.detail.contains("notes.txt"), "{i:?}");
    let (d, at) = planted(&raw);
    assert!(top(&d, 0, Some(at..at + raw.len() as u64), "compressed").title.starts_with("Raw deflate"));
    // A stream longer than the preview.
    let big: Vec<u8> = (0..40_000u32).flat_map(|i| (i * i).to_le_bytes()).collect();
    let (d, at) = planted(&compress_to_vec_zlib(&big, 6));
    assert_eq!(top(&d, at + 500, None, "compressed").title, "zlib stream");
}

#[test]
fn walked_formats() {
    // zstd: single segment, one-byte size, one raw block with the last flag.
    let mut z = vec![0x28, 0xB5, 0x2F, 0xFD, 0x20, 10, 0x51, 0, 0];
    z.extend(b"0123456789");
    let i = top(&planted(&z).0, 700, None, "compressed");
    assert_eq!((i.title.as_str(), i.range.clone()), ("Zstandard frame, 19 bytes to 10 bytes", Some(700..719)));
    // LZ4 frame from the reference tool: 64 KB blocks, header checksum 0x82 for 60 40.
    let mut l = vec![0x04, 0x22, 0x4D, 0x18, 0x60, 0x40, 0x82, 11, 0, 0, 0x80];
    l.extend(b"hello world\0\0\0\0");
    let i = top(&planted(&l).0, 700, None, "compressed");
    assert_eq!(i.range, Some(700..700 + l.len() as u64));
    l[6] ^= 1;
    assert!(ask(&planted(&l).0, 700, None).is_empty());
    let mut x = b"\x5D\0\0\x80\0\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF\0".to_vec();
    x.extend(noise(200, 9));
    assert_eq!(top(&planted(&x).0, 700, None, "compressed").title, "LZMA stream");
    // LZ4 block: literals, then nine overlapping matches, then five literals.
    let mut b = vec![0xF0, 5];
    b.extend(&PLAIN[..20]);
    b.extend([10, 0]);
    (0..9).for_each(|_| b.extend([0x24, b'x', b'y', 7, 0]));
    b.push(0x50);
    b.extend(b"abcde");
    let (d, at) = planted(&b);
    assert!(top(&d, 0, Some(at..at + b.len() as u64), "compressed").title.starts_with("LZ4 block"));
}

#[test]
fn lznt1_chunks() {
    // The example from [MS-XCA]: 142 bytes of text in one chunk of 59.
    let packed = [
        0x38u8, 0xB0, 0x88, 0x46, 0x23, 0x20, 0x00, 0x20, 0x47, 0x20, 0x41, 0x00, 0x10, 0xA2, 0x47, 0x01, 0xA0, 0x45, 0x20, 0x44, 0x00, 0x08, 0x45, 0x01,
        0x50, 0x79, 0x00, 0xC0, 0x45, 0x20, 0x05, 0x24, 0x13, 0x88, 0x05, 0xB4, 0x02, 0x4A, 0x44, 0xEF, 0x03, 0x58, 0x02, 0x8C, 0x09, 0x16, 0x01, 0x48, 0x45,
        0x00, 0xBE, 0x00, 0x9E, 0x00, 0x04, 0x01, 0x18, 0x90, 0x00,
    ];
    let s = packed::unpacked(&packed).expect("decodes");
    assert_eq!(&s[..20], b"F# F# G A A G F# E D");
}

#[test]
fn checksum_fields() {
    let body = [LONG, &noise(100, 7)].concat();
    let crc = crc32fast::hash(&body);
    // [magic, length, crc, body], little-endian.
    let mut d = noise(64, 1);
    d.extend(b"PAK1");
    d.extend((body.len() as u32).to_le_bytes());
    let at = d.len() as u64;
    d.extend(crc.to_le_bytes());
    d.extend(&body);
    d.extend(noise(300, 2));
    let i = top(&d, at, None, "checksum");
    assert!(i.title.starts_with("CRC-32 of the following") && i.confidence > 0.95, "{i:?}");
    assert_eq!(i.action.unwrap().1, Suggestion::Select(at + 4..at + 4 + body.len() as u64));
    // A PNG chunk: length, type, data and a big-endian CRC over type and data.
    let mut d = noise(33, 1);
    let start = d.len() as u64;
    d.extend((body.len() as u32).to_be_bytes());
    d.extend(b"tEXt");
    d.extend(&body);
    let at = d.len() as u64;
    d.extend(crc32fast::hash(&d[start as usize + 4..]).to_be_bytes());
    d.extend(noise(50, 2));
    let i = top(&d, at, None, "checksum");
    assert_eq!(i.action.unwrap().1, Suggestion::Select(start + 4..at));
    // Trailing Adler-32 over the whole file, and a header CRC over a large remainder.
    let mut d = body.clone();
    d.extend(checksum::adler(&body).to_be_bytes());
    assert!(top(&d, body.len() as u64, None, "checksum").title.starts_with("Adler-32 of the preceding"));
    let big = noise(100_000, 11);
    let mut d = b"HDR0".to_vec();
    d.extend(crc32fast::hash(&big).to_le_bytes());
    d.extend(&big);
    assert_eq!(top(&d, 4, None, "checksum").action.unwrap().1, Suggestion::Select(8..100_008));
}

#[test]
fn checksum_beside_selection() {
    let (mut d, at) = planted(PLAIN);
    let end = at as usize + PLAIN.len();
    let sel = Some(at..end as u64);
    d[end..end + 4].copy_from_slice(&crc32fast::hash(PLAIN).to_le_bytes());
    assert_eq!(top(&d, at, sel.clone(), "checksum").title, "CRC-32 after the selection");
    d[end..end + 4].copy_from_slice(&[0x11; 4]);
    // A Modbus request to write two registers.
    let (d, at) = planted(b"\x11\x10\0\x01\0\x02\x04\0\x0A\x01\x02\xC6\xF0");
    assert_eq!(top(&d, at, Some(at..at + 11), "checksum").title, "CRC-16/MODBUS after the selection");
}

#[test]
fn known_constants() {
    let put = |b: &[u8]| planted(b);
    let (d, at) = put(&0x9E3779B9u32.to_le_bytes());
    for c in at..at + 4 {
        assert!(top(&d, c, None, "crypto-constant").title.contains("TEA"));
    }
    let (d, at) = put(&0xCBF29CE484222325u64.to_le_bytes());
    assert!(top(&d, at + 6, None, "crypto-constant").title.contains("FNV-1 64"));
    // Published values: Metasploit's LoadLibraryA and VirtualAlloc, and plain ROR-13.
    assert_eq!(constants::block_api("kernel32.dll", "LoadLibraryA"), 0x0726774C);
    assert_eq!(constants::block_api("kernel32.dll", "VirtualAlloc"), 0xE553A458);
    let (d, at) = put(&0xE553A458u32.to_le_bytes());
    assert_eq!(top(&d, at, None, "api-hash").title, "Hash of kernel32!VirtualAlloc");
    let (d, at) = put(&0xEC0E4E8Eu32.to_le_bytes());
    assert_eq!(top(&d, at, None, "api-hash").title, "Hash of kernel32!LoadLibraryA");
}

#[test]
fn tables_from_any_entry() {
    let crc: Vec<u8> = checksum::crc_table(0xEDB88320).iter().flat_map(|w| w.to_le_bytes()).collect();
    let (d, at) = planted(&crc);
    for c in [0, 1, 517, 1023] {
        let i = top(&d, at + c, None, "crypto-table");
        assert_eq!((i.title.as_str(), i.range.clone()), ("CRC-32 table", Some(at..at + 1024)));
    }
    // One wrong entry and it is some other table.
    let mut d = d;
    d[at as usize + 300] ^= 1;
    assert!(ask(&d, at + 517, None).is_empty());
    // SHA-256 K starts 428A2F98 71374491, SHA-512 K starts 428A2F98D728AE22.
    let k: Vec<u8> = [0x428A2F98u32, 0x71374491, 0xB5C0FBCF, 0xE9B5DBA5].iter().flat_map(|w| w.to_le_bytes()).collect();
    assert!(ask(&planted(&k).0, 700, None).is_empty(), "a fragment is not the table");
}

#[test]
fn der_and_key_blobs() {
    // DigestInfo for SHA-256.
    let mut der = vec![0x30, 0x31, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05, 0x00, 0x04, 0x20];
    der.extend(noise(32, 12));
    let (d, at) = planted(&der);
    let i = top(&d, at + 30, None, "secret");
    assert_eq!((i.title.as_str(), i.range), ("SHA-256 digest", Some(at + 19..at + 51)));
    let mut der = vec![0x02, 0x82, 0x01, 0x01, 0x00];
    der.extend(noise(256, 13));
    der.extend([0x02, 0x03, 0x01, 0x00, 0x01]);
    let (d, at) = planted(&der);
    let i = top(&d, at + 200, None, "secret");
    assert_eq!(i.title, "RSA-2048 modulus");
    assert!(i.detail.contains("65537"));
    let mut blob = b"\x06\x02\0\0\0\x24\0\0RSA1\0\x04\0\0\x01\0\x01\0".to_vec();
    blob.extend(noise(128, 14));
    let (d, at) = planted(&blob);
    assert_eq!(top(&d, at + 60, None, "secret").title, "RSA-1024 public key");
    // Most random blocks qualify at all three sizes.
    let kept = (0..1000).filter(|&i| [16, 32, 64].iter().all(|&n| secrets::random(&noise(n, i * 77 + 5)))).count();
    assert!(kept > 600, "{kept}");
    assert!(ask(&planted(&[&[0x10, 0, 0, 0][..], &noise(16, 15)].concat()).0, 705, None).is_empty());
    let mut key = vec![0x20, 0, 0, 0];
    key.extend(noise(32, 15));
    let (d, at) = planted(&key);
    assert!(top(&d, at + 10, None, "secret").title.starts_with("32 random bytes"));
}

/// The same bytes are a build hash once the debug directory of a PE points at them.
#[test]
fn build_hash_is_not_a_key() {
    let mut d = vec![0; 0x800];
    let mut put = |at: usize, b: &[u8]| d[at..at + b.len()].copy_from_slice(b);
    put(0, b"MZ");
    put(0x3C, &[0x80]);
    put(0x80, b"PE\0\0\x64\x86\x01");
    put(0x80 + 20, &[0xF0, 0]);
    put(0x98, &[0x0B, 0x02]);
    put(0x98 + 112 + 48, &[0, 0x10, 0, 0, 28]);
    // One section: 0x1000 in memory, 0x200 bytes at 0x400.
    put(0x188 + 12, &[0, 0x10, 0, 0, 0, 2, 0, 0, 0, 4]);
    put(0x400 + 12, &[16]);
    put(0x400 + 24, &[0, 5]);
    put(0x500, &[32]);
    put(0x504, &noise(32, 15));
    assert_eq!(top(&d, 0x510, None, "secret").title, "Hash identifying this build");
    d[0x400 + 12] = 2;
    assert!(top(&d, 0x510, None, "secret").title.starts_with("32 random bytes"));
    // Broken headers.
    for at in (0x3C..0x40).chain(0x80..0x1B0) {
        let mut d = d.clone();
        d[0x400 + 12] = 16;
        d[at] = 0xFF;
        ask(&d, 0x510, None);
    }
}

/// Silence on noise, wherever the cursor or selection is.
#[test]
fn quiet_on_noise() {
    let d = noise(200_000, 21);
    let said: Vec<_> = (0..3000u64).flat_map(|i| ask_in(&Snapshot::from_vec(d[(i * 60) as usize..(i * 60) as usize + 8000].to_vec()), 4000, (i % 3 == 0).then_some(4000..4000 + i % 200))).collect();
    // A 16-bit checksum may match by chance beside a selection.
    let bad: Vec<_> = said.iter().filter(|i| i.confidence > 0.65).collect();
    assert!(bad.is_empty() && said.len() < 5, "{said:?}");
}

/// Nothing but true statements about real code: constants and tables, which match exactly.
#[test]
fn quiet_on_code() {
    let exe = image::tests::own_binary();
    let img = std::sync::Arc::new(image::parse(&exe).unwrap());
    let text = img.sections.iter().find(|s| s.exec).unwrap().range();
    let snap = Snapshot::from_vec(exe);
    let step = (text.end - text.start) / 6000;
    let mut bad = vec![];
    for i in 0..6000 {
        let cursor = text.start + i * step;
        let image = (i % 2 == 0).then_some(&img);
        let v = detect(&Input { snap: &snap, image, model: None, cursor, selection: None, little_endian: true, arch: Arch::X64, known: None });
        bad.extend(v.into_iter().filter(|i| !matches!(i.id, "crypto-table" | "crypto-constant" | "api-hash")).map(|v| (cursor, v)));
    }
    assert!(bad.is_empty(), "{bad:?}");
}

#[test]
fn survives_anything() {
    assert!(ask(&[], 0, None).is_empty());
    assert!(ask(&[], 5, Some(3..9)).is_empty());
    let mut inputs: Vec<Vec<u8>> = vec![vec![0], vec![0xFF; 300], vec![0; 300], vec![b'A'; 70_000], b"<~".to_vec(), b"x".to_vec(), b"\n\n".to_vec()];
    // Every signature, cut short or followed by junk.
    for s in [&b"\x78\x9C"[..], b"\x1F\x8B\x08\x1F", b"\x28\xB5\x2F\xFD\xE7", b"\x04\x22\x4D\x18\x7F", b"\x5D\0\0\x80\0", b"\xFF\xBF", b"\x30\x82", b"\x02\x82\x01\x01\0", b"RSA1\0\x04\0\0", b"\x04\x40", b"====", b"\\x41", b"0x"] {
        for n in [0, 1, 2, 3, 5, 9, 17, 40, 300] {
            inputs.push([s, &noise(n, n as u64 + 1)].concat());
            inputs.push([&noise(n, 77)[..], s].concat());
        }
    }
    for (k, d) in inputs.iter().enumerate() {
        let n = d.len() as u64;
        for c in (0..n.min(40)).chain(n.saturating_sub(20)..=n + 1) {
            ask(d, c, None);
            ask(d, c, Some(c..n));
            ask(d, c, Some(c / 2..c));
            ask(d, c, Some(c..c + k as u64 % 60));
        }
    }
    ask(&noise(100, 1), u64::MAX, Some(u64::MAX - 1..u64::MAX));
}

/// Cursor density per file: what fires, how often, and how long it takes.
#[test]
#[ignore = "measurement on System32"]
fn survey() {
    let per = std::env::var("POINTS").ok().and_then(|p| p.parse().ok()).unwrap_or(4000u64);
    let shown = std::env::var("SHOW").ok();
    let select = std::env::var("SELECT").is_ok();
    let names = std::env::var("FILES").unwrap_or("ntdll.dll kernel32.dll shell32.dll crypt32.dll notepad.exe bcryptprimitives.dll mshtml.dll wininet.dll user32.dll drivers/tcpip.sys d3d11.dll sqlite3.dll curl.exe en-US/shell32.dll.mui".into());
    let mut total = std::collections::BTreeMap::<&str, usize>::new();
    let (mut n, mut worst, mut sum) = (0u64, 0u128, 0u128);
    let mut times = vec![];
    for f in names.split_whitespace() {
        let Ok(d) = std::fs::read(format!("C:/Windows/System32/{f}")) else { continue };
        let img = image::parse(&d).map(std::sync::Arc::new);
        let snap = Snapshot::from_vec(d);
        let mut count = std::collections::BTreeMap::<&str, usize>::new();
        let mut last = String::new();
        for i in 0..per {
            let r = noise(8, i * 7919 + 1).iter().fold(0u64, |a, &b| a << 8 | b as u64);
            let cursor = r % snap.len();
            let selection = select.then(|| cursor..cursor + 4 + (r >> 40) % 96);
            let input = Input { snap: &snap, image: img.as_ref().filter(|_| i % 2 == 0), model: None, cursor, selection, little_endian: true, arch: Arch::X64, known: None };
            let mut v = vec![];
            // The quicker of two runs, since other processes interrupt.
            let t = (0..2)
                .map(|_| {
                    let t = std::time::Instant::now();
                    v = detect(&input);
                    t.elapsed().as_nanos()
                })
                .min()
                .unwrap();
            times.push(t);
            if n > 0 && t > worst {
                worst = t;
                last = format!("{f} {cursor:X} {:?}", v.first().map(|v| v.id));
            }
            sum += t;
            n += 1;
            for v in v {
                *count.entry(v.id).or_default() += 1;
                *total.entry(v.id).or_default() += 1;
                if shown.as_ref().is_some_and(|s| s == "all" || s.contains(v.id)) {
                    println!("  {f} {cursor:X} [{}] {} | {} {:.2}", v.id, v.title, v.detail, v.confidence);
                }
            }
        }
        println!("{f}: {count:?} worst {worst} ns at {last}");
    }
    times.sort();
    println!("slowest {:?}", &times[times.len() - 12..]);
    println!("{n} positions: {total:?}; mean {} ns, p99 {} ns, worst {worst} ns", sum / n as u128, times[times.len() * 99 / 100]);
}

/// Recall on real strings, enciphered and planted over data in a real binary.
#[test]
#[ignore = "measurement on System32"]
fn recall() {
    let read = |f: &str| std::fs::read(format!("C:/Windows/System32/{f}")).unwrap();
    let strings: Vec<Vec<u8>> = ["curl.exe", "msi.dll", "wininet.dll"]
        .iter()
        .flat_map(|f| crate::re::strings::extract(&Snapshot::from_vec(read(f)), 10, &Default::default()))
        .filter(|h| h.wide)
        .map(|h| h.text.into_bytes())
        .collect();
    let host = read("crypt32.dll");
    let rnd = noise(1 << 20, 99);
    for klen in [1usize, 2, 4, 8, 16, 0] {
        for want in [12usize, 16, 24, 32, 64, 128, 256] {
            let (mut hit, mut key_ok, mut wrong, mut n) = (0, 0, 0, 0);
            let mut conf = 0.0;
            for i in 0..300usize {
                let r = |k: usize| rnd[(i * 41 + klen * 7 + want + k) % rnd.len()] as usize;
                // Several strings joined by terminators when one is too short.
                let mut plain = vec![];
                let mut j = r(0) << 8 | r(1);
                while plain.len() < want {
                    plain.extend(&strings[j * 31 % strings.len()]);
                    plain.push(0);
                    j += 1;
                }
                plain.truncate(want);
                let key: Vec<u8> = if klen == 0 { (0..=255).map(|k| (r(2) as u8).wrapping_add(k)).collect() } else { (0..klen).map(|k| r(3 + k) as u8 | 1).collect() };
                let mut enc = plain.clone();
                crate::re::patch::apply(&mut enc, crate::re::patch::Op::Xor, &key);
                let at = 0x130000 + (r(20) << 8 | r(21)) * 5;
                let mut d = host[at - 9000..at + 9000].to_vec();
                d[9000..9000 + want].copy_from_slice(&enc);
                let cursor = 9000 + r(22) * want / 256;
                n += 1;
                let v = ask(&d, cursor as u64, None);
                if let Some(x) = v.iter().find(|x| x.id == "xor") {
                    hit += 1;
                    conf += x.confidence;
                    let Some((_, Suggestion::Decode { range, op, key })) = &x.action else { continue };
                    let (a, b) = (range.start.max(9000) as usize, range.end.min(9000 + want as u64) as usize);
                    let mut got = d[range.start as usize..range.end as usize].to_vec();
                    crate::re::patch::apply(&mut got, *op, key);
                    if a < b && got[a - range.start as usize..b - range.start as usize] == plain[a - 9000..b - 9000] {
                        key_ok += 1;
                    } else if std::env::var("SHOW").is_ok() {
                        println!("WRONG {} | {} | {}", x.title, x.detail, String::from_utf8_lossy(&plain));
                    }
                }
                if std::env::var("SHOW").is_ok() && v.first().is_none_or(|x| x.id != "xor") {
                    println!("MISS key {} {:?} | {}", key[0], v.first().map(|v| &v.title), String::from_utf8_lossy(&plain));
                }
                wrong += v.iter().any(|x| x.id != "xor") as usize;
            }
            println!("key {klen:2} text {want:3}: found {:3}% exact {:3}% other insights {wrong} mean confidence {:.2}", hit * 100 / n, key_ok * 100 / n, conf / hit.max(1) as f32);
        }
    }
}

/// Names of functions, which say little about the case of a letter.
const NAMES: &[u8] = b"kernel32.dll\0CreateRemoteThread\0VirtualAllocEx\0WriteProcessMemory\0OpenProcess\0advapi32.dll\0RegSetValueExA\0";

#[test]
fn keys_have_every_bit_right() {
    let keys: [&[u8]; 8] = [
        b"\x2C\x72\x08\x66",
        b"\xB9\x80\x03\x2B",
        b"\x0A\x24",
        b"\x2F\xF4\x55",
        b"\x39\x0C\x8C\x7D\x72\x47\x34\x2C",
        b"\xDE\xAD\xBE\xEF",
        b"\x91\x37\xC4\x5E\x02\x6B\xD8\xAF\x13\x74\xE9\x3C",
        b"\xF1\x22\x6D\x84\x0B\x97\x5A\xC3\x3E\x70\xB8\x15\xDC\x49\xA6\x67",
    ];
    let mut silent = 0;
    for (n, key) in keys.iter().enumerate() {
        for plain in [NAMES, LONG, &[NAMES, NAMES].concat()] {
            let (d, at) = planted(&encoded(plain, Op::Xor, key));
            let end = at + plain.len() as u64;
            for (cursor, selection) in [(at + 5, None), (at + plain.len() as u64 / 2, None), (at, Some(at..end))] {
                // Saying nothing about a long key over a short text is fine, and so it is when the
                // enciphered text is still printable. A wrong key is not. Below 0.7 nothing is shown.
                let Some(i) = ask(&d, cursor, selection.clone()).into_iter().find(|i| i.id == "xor" && i.confidence >= 0.7) else {
                    silent += 1;
                    continue;
                };
                let r = i.range.clone().unwrap();
                let (a, b) = (r.start.max(at), r.end.min(end));
                let got = undone(&d, &i);
                assert_eq!(got[(a - r.start) as usize..(b - r.start) as usize], plain[(a - at) as usize..(b - at) as usize], "key {n} at {cursor}, {selection:?}: {i:?}");
                assert!(b - a > plain.len() as u64 * 3 / 4, "{i:?}");
                let Some((_, Suggestion::Decode { key: k, .. })) = &i.action else { panic!("{i:?}") };
                assert_eq!(k.len(), key.len(), "key {n}: {i:?}");
            }
        }
    }
    println!("{silent} of 72 without an answer");
    assert!(silent <= 14, "{silent} of 72 without an answer");
}

#[test]
fn a_match_as_long_as_the_selection_is_quick() {
    // Run lengths of LZ4 are written as any number of FF bytes, here 260,000 of them.
    let mut d = vec![0xFF; 256 << 10];
    d[..4].copy_from_slice(&[0x1F, 0x41, 1, 0]);
    *d.last_mut().unwrap() = 0;
    d.extend([1, 2, 3, 4]);
    let snap = Snapshot::from_vec(d);
    let took = (0..3).map(|_| {
        let t = std::time::Instant::now();
        ask_in(&snap, 0, Some(0..256 << 10));
        t.elapsed()
    });
    let took = took.min().unwrap();
    assert!(took.as_millis() < if cfg!(debug_assertions) { 15 } else { 10 });
}
