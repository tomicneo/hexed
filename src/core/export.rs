//! Copy formats, and the forgiving hex parser used when pasting.
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Hex,
    HexCompact,
    Text,
    C,
    Rust,
    Python,
    Escaped,
    Base64,
    Yara,
    Dump,
}

impl Format {
    pub const ALL: [Format; 10] = [
        Format::Hex,
        Format::HexCompact,
        Format::Text,
        Format::C,
        Format::Rust,
        Format::Python,
        Format::Escaped,
        Format::Base64,
        Format::Yara,
        Format::Dump,
    ];
    pub fn label(self) -> &'static str {
        ["Hex", "Hex, compact", "Text", "C array", "Rust array", "Python bytes", "Escaped string", "Base64", "YARA hex string", "Hex dump"][self as usize]
    }
}

fn join(data: &[u8], sep: &str, prefix: &str) -> String {
    let mut s = String::with_capacity(data.len() * (2 + sep.len() + prefix.len()));
    for (i, b) in data.iter().enumerate() {
        if i > 0 {
            s.push_str(sep);
        }
        let _ = write!(s, "{prefix}{b:02X}");
    }
    s
}

/// `0x..` literals, twelve to a line.
fn literal(data: &[u8]) -> String {
    data.chunks(12).map(|c| format!("    {},\n", join(c, ", ", "0x"))).collect()
}

pub fn printable(b: u8) -> char {
    if (0x20..0x7F).contains(&b) { b as char } else { '.' }
}

pub fn format(data: &[u8], base: u64, f: Format) -> String {
    match f {
        Format::Hex => join(data, " ", ""),
        Format::HexCompact => join(data, "", ""),
        Format::Text => String::from_utf8_lossy(data).into_owned(),
        Format::C => format!("unsigned char data[{}] = {{\n{}}};", data.len(), literal(data)),
        Format::Rust => format!("const DATA: [u8; {}] = [\n{}];", data.len(), literal(data)),
        Format::Python => format!("b\"{}\"", join(data, "", "\\x")),
        Format::Escaped => join(data, "", "\\x"),
        Format::Base64 => base64(data),
        Format::Yara => format!("{{ {} }}", join(data, " ", "")),
        Format::Dump => data
            .chunks(16)
            .enumerate()
            .map(|(i, c)| {
                let text: String = c.iter().map(|&b| printable(b)).collect();
                format!("{:08X}  {:<47}  {}\n", base + i as u64 * 16, join(c, " ", ""), text)
            })
            .collect(),
    }
}

fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { A[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// Accepts `48 8B`, `488B`, `0x48, 0x8B`, `\x48\x8B`, `{ 48 8B }` and `{0x48, 0x8B};`.
/// Returns `None` when the text is not clearly hex.
pub fn parse_hex(s: &str) -> Option<Vec<u8>> {
    let s = s.replace("\\x", " ").replace("0x", " ").replace("0X", " ");
    let s = s.trim().trim_end_matches(';').trim();
    let mut out = Vec::new();
    for w in s.split(|c: char| c.is_whitespace() || matches!(c, ',' | '{' | '}' | '[' | ']')).filter(|w| !w.is_empty()) {
        if w.len() % 2 != 0 || !w.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        out.extend((0..w.len()).step_by(2).map(|i| u8::from_str_radix(&w[i..i + 2], 16).unwrap()));
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats() {
        let d = b"Man";
        assert_eq!(format(d, 0, Format::Hex), "4D 61 6E");
        assert_eq!(format(d, 0, Format::Python), r#"b"\x4D\x61\x6E""#);
        assert_eq!(format(d, 0, Format::Yara), "{ 4D 61 6E }");
        assert!(format(d, 0, Format::C).contains("data[3] = {\n    0x4D, 0x61, 0x6E,\n}"));
        assert!(format(d, 0x10, Format::Dump).starts_with("00000010  4D 61 6E "));
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    #[test]
    fn hex_roundtrips_through_every_literal_format() {
        let d: Vec<u8> = (0..=255).collect();
        for f in [Format::Hex, Format::HexCompact, Format::Escaped, Format::Yara] {
            assert_eq!(parse_hex(&format(&d, 0, f)).unwrap(), d, "{f:?}");
        }
        assert_eq!(parse_hex("{0x48, 0x8B};").unwrap(), [0x48, 0x8B]);
        assert_eq!(parse_hex("hello"), None);
        assert_eq!(parse_hex("123"), None);
        assert_eq!(parse_hex(""), None);
    }
}
