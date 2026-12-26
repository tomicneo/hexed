//! Interpret the bytes under the cursor as every common type, and encode edits back.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Kind {
    Bin,
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    U64,
    I64,
    F16,
    F32,
    F64,
    Uleb,
    Sleb,
    Utf8,
    Utf16,
    Guid,
    Time32,
    Time64,
    FileTime,
    DosTime,
}

impl Kind {
    pub const ALL: [Kind; 21] = [
        Kind::Bin,
        Kind::U8,
        Kind::I8,
        Kind::U16,
        Kind::I16,
        Kind::U32,
        Kind::I32,
        Kind::U64,
        Kind::I64,
        Kind::F16,
        Kind::F32,
        Kind::F64,
        Kind::Uleb,
        Kind::Sleb,
        Kind::Utf8,
        Kind::Utf16,
        Kind::Guid,
        Kind::Time32,
        Kind::Time64,
        Kind::FileTime,
        Kind::DosTime,
    ];

    pub fn label(self) -> &'static str {
        [
            "binary", "u8", "i8", "u16", "i16", "u32", "i32", "u64", "i64", "f16", "f32", "f64", "uleb128", "sleb128", "utf-8", "utf-16",
            "guid", "time32", "time64", "filetime", "dostime",
        ][self as usize]
    }

    /// Kinds whose displayed value can be typed back in.
    pub fn editable(self) -> bool {
        !matches!(self, Kind::F16 | Kind::Uleb | Kind::Sleb | Kind::Time32 | Kind::Time64 | Kind::FileTime | Kind::DosTime | Kind::Guid)
    }
}

fn uint(b: &[u8], n: usize, le: bool) -> Option<u64> {
    let b = b.get(..n)?;
    let fold = |a: u64, &x: &u8| a << 8 | x as u64;
    Some(if le { b.iter().rev().fold(0, fold) } else { b.iter().fold(0, fold) })
}

fn sext(v: u64, bits: u32) -> i64 {
    ((v << (64 - bits)) as i64) >> (64 - bits)
}

/// Returns `(value, encoded length)`.
pub fn uleb(b: &[u8]) -> Option<(u64, usize)> {
    let mut v = 0u64;
    for (i, &x) in b.iter().take(10).enumerate() {
        v |= ((x & 0x7F) as u64).checked_shl(7 * i as u32).unwrap_or(0);
        if x & 0x80 == 0 {
            return Some((v, i + 1));
        }
    }
    None
}

fn sleb(b: &[u8]) -> Option<(i64, usize)> {
    let (v, n) = uleb(b)?;
    let bits = (7 * n as u32).min(64);
    Some((sext(v, bits), n))
}

fn half(h: u16) -> f64 {
    let sign = if h >> 15 == 1 { -1.0 } else { 1.0 };
    let (e, m) = ((h >> 10) & 31, (h & 1023) as f64);
    sign * match e {
        0 => m * 2f64.powi(-24),
        31 if m == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        _ => (1.0 + m / 1024.0) * 2f64.powi(e as i32 - 15),
    }
}

/// As it is written: as few digits as say it, and a power of ten where there would be a row of zeros.
pub fn float(v: f64, single: bool) -> String {
    let a = v.abs();
    if v == 0.0 || !v.is_finite() || (1e-4..1e15).contains(&a) {
        if single { format!("{}", v as f32) } else { format!("{v}") }
    } else if single {
        format!("{:e}", v as f32)
    } else {
        format!("{v:e}")
    }
}

/// `YYYY-MM-DD hh:mm:ss` (UTC) for years 1..=9999.
pub fn unix_time(t: i64) -> Option<String> {
    let days = t.div_euclid(86400);
    let s = t.rem_euclid(86400);
    // Civil-from-days (Howard Hinnant).
    let z = days.checked_add(719_468)?;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    (1..=9999).contains(&y).then(|| format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60))
}

fn dos_time(v: u32) -> Option<String> {
    // Stored as time then date, each 16-bit.
    let (t, d) = (v & 0xFFFF, v >> 16);
    let (day, mon, year) = (d & 31, (d >> 5) & 15, 1980 + (d >> 9));
    let (s, m, h) = ((t & 31) * 2, (t >> 5) & 63, t >> 11);
    (day >= 1 && (1..=12).contains(&mon) && h < 24 && m < 60 && s < 60).then(|| format!("{year}-{mon:02}-{day:02} {h:02}:{m:02}:{s:02}"))
}

fn show_char(c: char) -> String {
    if c.is_control() { format!("U+{:04X}", c as u32) } else { format!("{c}   U+{:04X}", c as u32) }
}

/// Whether a letter cannot be seen, or changes how the text around it looks. In a text by somebody else it can
/// hide what the text says, or make it read as something that it is not.
pub fn unseen(c: char) -> bool {
    c.is_control() || matches!(c, '\u{AD}' | '\u{61C}' | '\u{115F}' | '\u{1160}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{3164}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}' | '\u{FFA0}' | '\u{E0000}'..='\u{E0FFF}')
}

/// A text on one line, of which all can be seen.
pub fn seen(text: &str) -> String {
    text.chars().map(|c| if c.is_control() || c.is_whitespace() { ' ' } else { c }).filter(|c| !unseen(*c)).collect()
}

/// The value at the start of `b`, with the number of bytes it occupies.
pub fn decode(kind: Kind, b: &[u8], le: bool) -> Option<(String, usize)> {
    let u = |n| uint(b, n, le);
    let i = |n: usize| u(n).map(|v| sext(v, n as u32 * 8));
    let s = |v: String, n| Some((v, n));
    match kind {
        Kind::Bin => s(format!("{:04b} {:04b}", b.first()? >> 4, b[0] & 15), 1),
        Kind::U8 => s(u(1)?.to_string(), 1),
        Kind::I8 => s(i(1)?.to_string(), 1),
        Kind::U16 => s(u(2)?.to_string(), 2),
        Kind::I16 => s(i(2)?.to_string(), 2),
        Kind::U32 => s(u(4)?.to_string(), 4),
        Kind::I32 => s(i(4)?.to_string(), 4),
        Kind::U64 => s(u(8)?.to_string(), 8),
        Kind::I64 => s(i(8)?.to_string(), 8),
        Kind::F16 => s(float(half(u(2)? as u16), true), 2),
        Kind::F32 => s(float(f32::from_bits(u(4)? as u32) as f64, true), 4),
        Kind::F64 => s(float(f64::from_bits(u(8)?), false), 8),
        Kind::Uleb => uleb(b).map(|(v, n)| (v.to_string(), n)),
        Kind::Sleb => sleb(b).map(|(v, n)| (v.to_string(), n)),
        Kind::Utf8 => {
            let n = match b.first()? {
                0..=0x7F => 1,
                0xC2..=0xDF => 2,
                0xE0..=0xEF => 3,
                0xF0..=0xF4 => 4,
                _ => return None,
            };
            let c = std::str::from_utf8(b.get(..n)?).ok()?.chars().next()?;
            s(show_char(c), n)
        }
        Kind::Utf16 => {
            let hi = u(2)? as u16;
            let lo = b.get(2..).and_then(|r| uint(r, 2, le)).map(|v| v as u16);
            let c = char::decode_utf16([hi].into_iter().chain(lo)).next()?.ok()?;
            s(show_char(c), c.len_utf16() * 2)
        }
        Kind::Guid => {
            let b = b.get(..16)?;
            let (a, c, d) = (uint(b, 4, le)?, uint(&b[4..], 2, le)?, uint(&b[6..], 2, le)?);
            let tail: String = b[10..].iter().map(|x| format!("{x:02X}")).collect();
            s(format!("{a:08X}-{c:04X}-{d:04X}-{:02X}{:02X}-{tail}", b[8], b[9]), 16)
        }
        Kind::Time32 => s(unix_time(u(4)? as i64)?, 4),
        Kind::Time64 => s(unix_time(i(8)?)?, 8),
        Kind::FileTime => {
            let v = u(8)?;
            // Values before 1970 are practically always noise.
            s(unix_time((v / 10_000_000) as i64 - 11_644_473_600).filter(|_| v > 116_444_736_000_000_000)?, 8)
        }
        Kind::DosTime => s(dos_time(u(4)? as u32)?, 4),
    }
}

/// Encode user input as `kind`. Integers accept decimal or `0x` hex.
pub fn encode(kind: Kind, text: &str, le: bool) -> Result<Vec<u8>, String> {
    let t = text.trim();
    let int = |bytes: usize, signed: bool| -> Result<Vec<u8>, String> {
        let bits = bytes as u32 * 8;
        let (neg, body) = t.strip_prefix('-').map_or((false, t), |b| (true, b));
        let mag = match body.strip_prefix("0x").or(body.strip_prefix("0X")) {
            Some(h) => i128::from_str_radix(h, 16),
            None => body.parse::<i128>(),
        }
        .map_err(|_| "not a number".to_string())?;
        let v = if neg { -mag } else { mag };
        // Hex literals may spell out the raw bits of a negative value.
        let raw_hex = signed && !neg && body.starts_with("0x");
        let (min, max) = if signed && !raw_hex { (-(1i128 << (bits - 1)), (1i128 << (bits - 1)) - 1) } else { (0, (1i128 << bits) - 1) };
        if v < min || v > max {
            return Err(format!("out of range for {}", kind.label()));
        }
        Ok(order((v as u64).to_le_bytes()[..bytes].to_vec(), le))
    };
    match kind {
        Kind::Bin => {
            let d: String = t.chars().filter(|c| !c.is_whitespace()).collect();
            u8::from_str_radix(&d, 2).map(|b| vec![b]).map_err(|_| "expected 8 binary digits".into())
        }
        Kind::U8 => int(1, false),
        Kind::I8 => int(1, true),
        Kind::U16 => int(2, false),
        Kind::I16 => int(2, true),
        Kind::U32 => int(4, false),
        Kind::I32 => int(4, true),
        Kind::U64 => int(8, false),
        Kind::I64 => int(8, true),
        Kind::F32 => t.parse::<f32>().map(|v| order(v.to_le_bytes().to_vec(), le)).map_err(|_| "not a number".into()),
        Kind::F64 => t.parse::<f64>().map(|v| order(v.to_le_bytes().to_vec(), le)).map_err(|_| "not a number".into()),
        Kind::Utf8 if !text.is_empty() => Ok(text.as_bytes().to_vec()),
        Kind::Utf16 if !text.is_empty() => Ok(text.encode_utf16().flat_map(|u| order(u.to_le_bytes().to_vec(), le)).collect()),
        _ => Err("cannot be edited".into()),
    }
}

fn order(mut v: Vec<u8>, le: bool) -> Vec<u8> {
    if !le {
        v.reverse();
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(k: Kind, b: &[u8], le: bool) -> String {
        decode(k, b, le).map(|v| v.0).unwrap_or("-".into())
    }

    #[test]
    fn integers_and_endianness() {
        let b = [0xFE, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0x80];
        assert_eq!(d(Kind::I8, &b, true), "-2");
        assert_eq!(d(Kind::I32, &b, true), "-2");
        assert_eq!(d(Kind::U16, &b, false), "65279");
        assert_eq!(d(Kind::U64, &b[..7], true), "-");
        assert_eq!(d(Kind::I64, &b, true), (i64::MIN + 0xFFFFFFFE).to_string());
    }

    #[test]
    fn floats_and_leb() {
        assert_eq!(d(Kind::F32, &1.5f32.to_le_bytes(), true), "1.5");
        assert_eq!(d(Kind::F64, &0.1f64.to_be_bytes(), false), "0.1");
        assert_eq!(d(Kind::F16, &[0x00, 0x3C], true), "1");
        assert_eq!(uleb(&[0xE5, 0x8E, 0x26]), Some((624485, 3)));
        assert_eq!(sleb(&[0xC0, 0xBB, 0x78]), Some((-123456, 3)));
        assert_eq!(uleb(&[0x80; 12]), None);
    }

    #[test]
    fn times_and_guid() {
        assert_eq!(unix_time(0).unwrap(), "1970-01-01 00:00:00");
        assert_eq!(unix_time(1_709_210_096).unwrap(), "2024-02-29 12:34:56");
        assert_eq!(unix_time(-1).unwrap(), "1969-12-31 23:59:59");
        assert_eq!(unix_time(i64::MAX), None);
        let ft = 133_536_836_960_000_000u64.to_le_bytes();
        assert_eq!(d(Kind::FileTime, &ft, true), "2024-02-29 12:34:56");
        let g = [0x78, 0x56, 0x34, 0x12, 0x34, 0x12, 0x78, 0x56, 1, 2, 3, 4, 5, 6, 7, 8];
        assert_eq!(d(Kind::Guid, &g, true), "12345678-1234-5678-0102-030405060708");
    }

    #[test]
    fn unicode() {
        assert_eq!(decode(Kind::Utf8, "é".as_bytes(), true).unwrap().1, 2);
        assert_eq!(decode(Kind::Utf8, &[0xFF, 0], true), None);
        let emoji: Vec<u8> = "🦀".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(decode(Kind::Utf16, &emoji, true).unwrap().1, 4);
    }

    #[test]
    fn encode_roundtrip_and_range() {
        for (k, v) in [(Kind::U8, "255"), (Kind::I16, "-300"), (Kind::U32, "4000000000"), (Kind::I64, "-9223372036854775808"), (Kind::U64, "18446744073709551615"), (Kind::F64, "3.25")] {
            for le in [true, false] {
                assert_eq!(d(k, &encode(k, v, le).unwrap(), le), v);
            }
        }
        assert_eq!(encode(Kind::U16, "0x1234", true).unwrap(), [0x34, 0x12]);
        assert_eq!(encode(Kind::I8, "0xFF", true).unwrap(), [0xFF]);
        assert!(encode(Kind::U8, "256", true).is_err());
        assert!(encode(Kind::I8, "-129", true).is_err());
        assert!(encode(Kind::U8, "-1", true).is_err());
        assert_eq!(encode(Kind::Bin, "1010 0101", true).unwrap(), [0xA5]);
    }
}
