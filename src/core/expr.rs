//! The "go to" expression language: hex by default, relative moves, VAs, names.

pub struct Context<'a> {
    pub cursor: u64,
    pub len: u64,
    /// Section, symbol or export name to file offset.
    pub resolve: &'a dyn Fn(&str) -> Option<u64>,
    pub va_to_offset: &'a dyn Fn(u64) -> Option<u64>,
    pub rva_to_offset: &'a dyn Fn(u64) -> Option<u64>,
    /// Plain numbers are virtual addresses: offsets mean nothing in a running program.
    pub addresses: bool,
}

/// A number by itself: hex, or decimal behind a `#`.
pub fn number(s: &str) -> Option<u64> {
    let s = s.replace(['_', '`'], "");
    if let Some(d) = s.strip_prefix('#') {
        return d.parse().ok();
    }
    let h = s.strip_prefix("0x").or(s.strip_prefix("0X")).unwrap_or(&s);
    let h = h.strip_suffix(['h', 'H']).unwrap_or(h);
    u64::from_str_radix(h, 16).ok()
}

fn term(s: &str, cx: &Context) -> Result<u64, String> {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    if lower == "$" || lower == "here" {
        return Ok(cx.cursor);
    }
    if lower == "end" {
        return Ok(cx.len.saturating_sub(1));
    }
    if let Some(p) = s.strip_suffix('%') {
        let p: f64 = p.trim().parse().map_err(|_| "bad percentage")?;
        return Ok((cx.len as f64 * (p / 100.0).clamp(0.0, 1.0)) as u64);
    }
    for (prefix, map) in [("va:", cx.va_to_offset), ("rva:", cx.rva_to_offset)] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let v = number(rest.trim()).ok_or("bad address")?;
            return map(v).ok_or_else(|| format!("{v:X} is not backed by file data"));
        }
    }
    if let Some(n) = number(s) {
        if cx.addresses && n > 0xFFFF {
            return (cx.va_to_offset)(n).ok_or_else(|| format!("{n:X} is not readable memory"));
        }
        // Too big to be an offset: almost certainly a virtual address.
        return if n < cx.len { Ok(n) } else { Ok((cx.va_to_offset)(n).unwrap_or(n)) };
    }
    (cx.resolve)(s).ok_or_else(|| format!("unknown name '{s}'"))
}

/// Evaluate to a file offset inside the document.
pub fn eval(input: &str, cx: &Context) -> Result<u64, String> {
    let s = input.trim();
    if s.is_empty() {
        return Err(String::new());
    }
    let check = |v: i128| {
        if v < 0 || v > cx.len as i128 {
            Err(format!("outside the file (0 to {:X})", cx.len))
        } else {
            Ok(v as u64)
        }
    };
    // Names may legitimately contain '+' or '-', so try the whole string first.
    if !s.starts_with(['+', '-'])
        && let Some(v) = (cx.resolve)(s)
    {
        return check(v as i128);
    }
    let mut total = if s.starts_with(['+', '-']) { cx.cursor as i128 } else { 0 };
    let mut sign = 1;
    let mut rest = s;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix(['+', '-']) {
            sign = if rest.starts_with('-') { -1 } else { 1 };
            rest = r;
        }
        let end = rest.find(['+', '-']).unwrap_or(rest.len());
        let (head, tail) = rest.split_at(end);
        // After the first term, values are plain distances.
        let first = total == 0 && std::ptr::eq(head.as_ptr(), s.as_ptr());
        let v = if first { term(head, cx)? } else { number(head.trim()).ok_or_else(|| format!("'{}' is not a number", head.trim()))? };
        total += sign * v as i128;
        rest = tail;
    }
    check(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(s: &str) -> Result<u64, String> {
        eval(
            s,
            &Context {
                cursor: 0x100,
                len: 0x1000,
                resolve: &|n| (n == ".text" || n == "op+add").then_some(0x400),
                va_to_offset: &|v| v.checked_sub(0x140001000).map(|r| r + 0x400),
                rva_to_offset: &|v| v.checked_sub(0x1000).map(|r| r + 0x400),
                addresses: false,
            },
        )
    }

    #[test]
    fn evaluates() {
        assert_eq!(go("200"), Ok(0x200));
        assert_eq!(go("0x200"), Ok(0x200));
        assert_eq!(go("200h"), Ok(0x200));
        assert_eq!(go("#200"), Ok(200));
        assert_eq!(go("+10"), Ok(0x110));
        assert_eq!(go("-10"), Ok(0xF0));
        assert_eq!(go("$ + 10 - 8"), Ok(0x108));
        assert_eq!(go(".text+20"), Ok(0x420));
        assert_eq!(go("op+add"), Ok(0x400));
        assert_eq!(go("140001010"), Ok(0x410));
        assert_eq!(go("va:140001010 + 4"), Ok(0x414));
        assert_eq!(go("rva:1010"), Ok(0x410));
        assert_eq!(go("50%"), Ok(0x800));
        assert_eq!(go("end"), Ok(0xFFF));
    }

    #[test]
    fn rejects() {
        assert!(go("-200").is_err());
        assert!(go("5000").is_err());
        assert!(go("nope").is_err());
        assert!(go("10+").is_err());
        assert!(go("").is_err());
    }
}
