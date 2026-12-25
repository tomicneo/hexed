//! Bytes at hand, and what an address in them leads to.
use super::*;
use crate::re::image::Section;
use std::borrow::Cow;

/// Characters checked at the start of a text.
const SAMPLE: usize = 256;

/// Where an address leads.
#[derive(Clone, Copy)]
pub enum Look<'a> {
    Null,
    /// Into the image, with the file offset if the file has bytes for it.
    In(&'a Section, Option<u64>),
    /// Cannot be checked, but has the form of an address.
    Maybe,
    No,
}

impl Look<'_> {
    pub fn offset(self) -> Option<u64> {
        if let Look::In(_, o) = self { o } else { None }
    }
    /// Could be a pointer to data.
    pub fn ok(self) -> bool {
        matches!(self, Look::In(..) | Look::Maybe)
    }
    pub fn null_or_ok(self) -> bool {
        !matches!(self, Look::No)
    }
    /// Could be a pointer to code.
    pub fn code(self) -> bool {
        matches!(self, Look::In(Section { exec: true, .. }, _) | Look::Maybe)
    }
}

/// How addresses in this file can be followed.
pub struct Space<'a> {
    pub snap: &'a Snapshot,
    /// Only when it maps addresses.
    pub image: Option<&'a Image>,
    /// 4 or 8.
    pub ptr: usize,
    /// A memory dump: addresses may lead to memory that was not saved.
    pub dump: bool,
    lo: u64,
    hi: u64,
}

pub struct Text {
    pub text: String,
    /// How much this looks like writing rather than chance.
    pub bits: f32,
    /// Followed by a terminator.
    pub ended: bool,
}

impl<'a> Space<'a> {
    pub fn new(env: &Env<'a>) -> Self {
        let (lo, hi) = env.image.and_then(|i| i.span()).map_or((u64::MAX, 0), |s| (s.start, s.end));
        let ptr = match env.image {
            Some(i) if i.arch != crate::re::image::Arch::Other => i.arch.ptr_size(),
            _ => env.types.ptr() as usize,
        };
        Self { snap: env.snap, image: env.image.filter(|_| hi > 0), ptr, dump: env.image.is_some_and(|i| i.format == "Minidump"), lo, hi }
    }

    pub fn look(&self, v: u64) -> Look<'a> {
        if v == 0 {
            return Look::Null;
        }
        let Some(image) = self.image else {
            return if self.plausible(v) { Look::Maybe } else { Look::No };
        };
        if (self.lo..self.hi).contains(&v)
            && let Some(s) = image.section_of(v)
        {
            return Look::In(s, Some(v - s.va).filter(|d| *d < s.size).map(|d| s.offset + d).filter(|o| *o < self.snap.len()));
        }
        if self.dump && self.plausible(v) { Look::Maybe } else { Look::No }
    }

    /// Has the form of an address, rather than of small numbers or text.
    pub fn plausible(&self, v: u64) -> bool {
        let letter = |w: u64| (0x20..0x7F).contains(&w);
        if self.ptr == 8 {
            let (low, high) = (v as u32, v >> 32);
            let user = (1..0x8000).contains(&high) && !(letter(v & 0xFFFF) && letter(v >> 16 & 0xFFFF) && letter(high));
            let kernel = (0xFFFF_8000..0xFFFF_FFFF).contains(&high);
            // Six bytes that are all tiny are six small numbers.
            let small = v.to_le_bytes().iter().all(|b| *b < 0x10);
            (user || kernel) && low >= 0x1000 && low < 0xFFFF_FF00 && !small
        } else {
            let text = v.to_le_bytes()[..4].iter().all(|b| (0x20..0x7F).contains(b)) || (letter(v & 0xFFFF) && letter(v >> 16));
            (0x1_0000..0xFFFE_0000).contains(&v) && !text
        }
    }

    /// Evidence, in bits, that a value which leads somewhere is a pointer.
    pub fn worth(&self, l: Look) -> f32 {
        match (l, self.ptr) {
            (Look::In(..), 8) => 14.0,
            // A big image covers much of the 32-bit range.
            (Look::In(..), _) => (32.0 - ((self.hi - self.lo).max(1) as f32).log2()).clamp(2.0, 10.0),
            (Look::Maybe, 8) => 8.0,
            (Look::Maybe, _) => 1.0,
            _ => 0.0,
        }
    }

    pub fn peek(&self, offset: u64, len: u64) -> Cow<'a, [u8]> {
        if offset >= self.snap.len() { Cow::Borrowed(&[]) } else { self.snap.slice(offset..offset.saturating_add(len)) }
    }
    pub fn u32_at(&self, offset: u64) -> Option<u32> {
        Some(u32::from_le_bytes(self.peek(offset, 4).as_ref().try_into().ok()?))
    }
    /// The pointer stored at an address.
    pub fn deref(&self, va: u64) -> Option<u64> {
        let b = self.peek(self.look(va).offset()?, self.ptr as u64);
        (b.len() == self.ptr).then(|| b.iter().rev().fold(0, |v, &x| v << 8 | x as u64))
    }

    /// Exactly `units` characters of UTF-16 at a file offset. Of long ones only the start and the
    /// end are read, and only they count: a claimed length may be anything.
    pub fn wide(&self, offset: u64, units: usize) -> Option<Text> {
        let n = units.min(SAMPLE);
        let read = |at: usize| -> Vec<u16> { self.peek(offset + at as u64 * 2, n as u64 * 2).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect() };
        let u = read(0);
        let mut bits = 0.0;
        for &c in u.get(..n)? {
            bits += wide_bits(c)?;
        }
        if units > n && !read(units - n).get(..n)?.iter().all(|&c| wide_bits(c).is_some()) {
            return None;
        }
        let ended = *self.peek(offset + units as u64 * 2, 2) == [0, 0];
        Some(Text { text: String::from_utf16_lossy(&u), bits, ended })
    }
    /// Exactly `len` characters of ASCII at a file offset, read likewise.
    pub fn narrow(&self, offset: u64, len: usize) -> Option<Text> {
        let n = len.min(SAMPLE);
        let read = |at: usize| Some(self.peek(offset + at as u64, n as u64)).filter(|b| b.len() == n && b.iter().all(|&c| printable(c)));
        let b = read(0)?;
        read(len - n)?;
        Some(Text { text: b.iter().map(|&c| c as char).collect(), bits: n as f32 * 1.4, ended: *self.peek(offset + len as u64, 1) == [0] })
    }
    /// Is there text up to its terminator? Says whether it is UTF-16, and how many characters.
    pub fn measure(&self, offset: u64) -> Option<(bool, usize)> {
        let b = self.peek(offset, 256);
        let n = b.iter().position(|&c| !printable(c)).unwrap_or(b.len());
        if n >= 3 {
            return (b.get(n) == Some(&0) || n == b.len()).then_some((false, n));
        }
        let (mut bits, mut n) = (0.0, 0);
        for c in b.chunks_exact(2) {
            match u16::from_le_bytes([c[0], c[1]]) {
                0 => return (n >= 2 && bits >= 7.0 * n as f32).then_some((true, n)),
                c => bits += wide_bits(c)?,
            }
            n += 1;
        }
        // Longer than what was read.
        (n == 128 && bits >= 7.0 * n as f32).then_some((true, n))
    }
    /// That text. The flag is true for UTF-16.
    pub fn text(&self, offset: u64) -> Option<(bool, Text)> {
        let (wide, n) = self.measure(offset)?;
        if wide { self.wide(offset, n) } else { self.narrow(offset, n) }.map(|t| (wide, t))
    }
}

pub fn printable(c: u8) -> bool {
    (0x20..0x7F).contains(&c) || matches!(c, b'\t' | b'\r' | b'\n')
}

/// Evidence that one UTF-16 unit belongs to text. `None` if it does not.
fn wide_bits(c: u16) -> Option<f32> {
    match c {
        9 | 10 | 13 | 0x20..0x7F => Some(9.0),
        0xA0..0x250 => Some(6.0),
        _ => char::from_u32(c as u32).is_some_and(|c| c.is_alphanumeric()).then_some(0.5),
    }
}

/// A stretch of the file read at once. Positions are indexes into it.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub space: &'a Space<'a>,
    pub buf: &'a [u8],
    pub start: u64,
    /// Address of `buf[0]`. All of `buf` is then in one section.
    pub va: Option<u64>,
    pub exec: bool,
}

impl View<'_> {
    pub fn bytes(&self, i: usize, n: usize) -> Option<&[u8]> {
        self.buf.get(i..i.checked_add(n)?)
    }
    pub fn u8(&self, i: usize) -> Option<u8> {
        self.buf.get(i).copied()
    }
    pub fn u16(&self, i: usize) -> Option<u16> {
        Some(u16::from_le_bytes(self.buf.get(i..i + 2)?.try_into().ok()?))
    }
    pub fn u32(&self, i: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.buf.get(i..i + 4)?.try_into().ok()?))
    }
    pub fn u64(&self, i: usize) -> Option<u64> {
        Some(u64::from_le_bytes(self.buf.get(i..i + 8)?.try_into().ok()?))
    }
    pub fn ptr(&self, i: usize) -> Option<u64> {
        if self.space.ptr == 8 { self.u64(i) } else { self.u32(i).map(u64::from) }
    }
    pub fn at(&self, i: usize) -> Option<Look<'_>> {
        self.ptr(i).map(|v| self.space.look(v))
    }
    pub fn zero(&self, i: usize, n: usize) -> bool {
        self.bytes(i, n).is_some_and(|b| b.iter().all(|&x| x == 0))
    }
    pub fn va_of(&self, i: usize) -> Option<u64> {
        self.va.map(|v| v.wrapping_add(i as u64))
    }
    /// What alignment is judged by: the address if known, else the file offset.
    pub fn place(&self) -> u64 {
        self.va.unwrap_or(self.start)
    }
    /// Pick the 32-bit or the 64-bit layout.
    pub fn w<T>(&self, x86: T, x64: T) -> T {
        if self.space.ptr == 8 { x64 } else { x86 }
    }
}
