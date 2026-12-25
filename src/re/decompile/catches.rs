//! Where the exceptions of C++ are caught. The compiler of Microsoft writes that into tables, of which
//! the code of the function says nothing.
use super::Range;
use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

/// More of anything than a function has.
const MOST: u32 = 5000;

/// The part of a function that is watched, and where its exceptions are caught.
pub type Catch = (Range<u64>, Vec<u64>);

/// Numbers one after the other in the image.
struct Reader<'a> {
    bytes: &'a dyn Fn(u64, &mut [u8]) -> usize,
    /// What addresses in the tables count from.
    base: u64,
    at: u64,
}

impl Reader<'_> {
    fn go(&self, at: u64) -> Self {
        Self { at, ..*self }
    }

    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut b = [0; N];
        let n = (self.bytes)(self.at, &mut b);
        self.at = self.at.checked_add(N as u64)?;
        (n == N).then_some(b)
    }

    fn word(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    fn address(&mut self) -> Option<u64> {
        self.base.checked_add(self.word()? as u64)
    }

    /// A number whose first bits say how many bytes it has.
    fn short(&mut self) -> Option<u32> {
        let first = self.take::<1>()?[0];
        let more = first.trailing_ones().min(4);
        if more == 4 {
            return self.word();
        }
        let mut all = first as u32;
        for i in 1..=more {
            all |= (self.take::<1>()?[0] as u32) << (8 * i);
        }
        Some(all >> (more + 1))
    }
}

/// States that are watched, and by what.
struct Try {
    states: Range<u32>,
    at: Vec<u64>,
}

/// The older tables, which begin with their version. What follows the parts that are watched is the
/// place of the list that says which address has which state.
fn plain(mut r: Reader, wide: bool) -> Option<(Vec<Try>, u32, u64)> {
    if !matches!(r.word()? & 0x1FFF_FFFF, 0x1993_0520..=0x1993_0522) {
        return None;
    }
    let (_states, _unwind) = (r.word()?, r.word()?);
    let (count, mut list) = (r.word()?, r.address()?);
    let (places, map) = (r.word()?, r.address()?);
    let tries = (0..count.min(MOST)).map(|_| {
        let mut one = r.go(list);
        list += 20;
        let (low, high, _last, handlers, mut at) = (one.word()?, one.word()?, one.word()?, one.word()?, one.address()?);
        let at = (0..handlers.min(MOST)).map(|_| {
            let mut one = r.go(at + 12);
            at += if wide { 20 } else { 16 };
            one.address()
        });
        Some(Try { states: low..high.checked_add(1)?, at: at.collect::<Option<_>>()? })
    });
    Some((tries.collect::<Option<_>>()?, places, map))
}

/// The newer ones, which are packed.
fn packed(mut r: Reader, function: u64) -> Option<Vec<Catch>> {
    let head = r.take::<1>()?[0];
    let (separated, flags, unwinds, tries) = (head & 2 != 0, head & 4 != 0, head & 8 != 0, head & 16 != 0);
    if head & 0x80 != 0 || !tries {
        return None;
    }
    if flags {
        r.short()?;
    }
    if unwinds {
        r.word()?;
    }
    let (list, map) = (r.address()?, r.address()?);
    let (mut list, mut map) = (r.go(list), r.go(map));
    let tries = (0..list.short()?.min(MOST)).map(|_| {
        let (low, high, _last) = (list.short()?, list.short()?, list.short()?);
        let at = list.address()?;
        let mut one = list.go(at);
        let at = (0..one.short()?.min(MOST)).map(|_| {
            let head = one.take::<1>()?[0];
            if head & 1 != 0 {
                one.short()?;
            }
            if head & 2 != 0 {
                one.word()?;
            }
            if head & 4 != 0 {
                one.short()?;
            }
            let at = one.address()?;
            for _ in 0..head >> 4 & 3 {
                if head & 8 != 0 { one.word()? } else { one.short()? };
            }
            Some(at)
        });
        Some(Try { states: low..high.checked_add(1)?, at: at.collect::<Option<_>>()? })
    });
    let tries: Vec<Try> = tries.collect::<Option<_>>()?;
    if separated {
        // A list for each piece of the function. The one asked for is that which begins there.
        let mut pieces = map.go(map.at);
        let found = (0..pieces.short()?.min(MOST)).find_map(|_| {
            let (start, at) = (pieces.address()?, pieces.address()?);
            (start == function).then_some(at)
        });
        map = map.go(found?);
    }
    let mut at = function;
    let places = (0..map.short()?.min(MOST)).map(|_| {
        at = at.checked_add(map.short()? as u64)?;
        Some((at, map.short()?.checked_sub(1)))
    });
    let places: Vec<_> = places.collect::<Option<_>>()?;
    Some(spread(&tries, &places))
}

/// From states to addresses: `places` says from where on the function is in which one, if in any.
fn spread(tries: &[Try], places: &[(u64, Option<u32>)]) -> Vec<Catch> {
    let mut out = vec![];
    for t in tries {
        let watched = |p: &(u64, Option<u32>)| p.1.is_some_and(|s| t.states.contains(&s));
        let mut from = 0;
        while let Some(first) = places[from..].iter().position(watched).map(|n| from + n) {
            let end = places[first..].iter().position(|p| !watched(p)).map_or(places.len(), |n| first + n);
            out.push((places[first].0..places.get(end).map_or(u64::MAX, |p| p.0), t.at.clone()));
            from = end;
        }
    }
    out
}

/// Those of an x64 function whose handler has its table named at `data`.
pub fn wide(bytes: &dyn Fn(u64, &mut [u8]) -> usize, base: u64, function: u64, data: u64, new: bool) -> Option<Vec<Catch>> {
    let info = Reader { bytes, base, at: data }.address()?;
    let r = Reader { bytes, base, at: info };
    if new {
        return packed(r, function);
    }
    let (tries, count, map) = plain(r.go(info), true)?;
    let mut map = r.go(map);
    let places = (0..count.min(MOST)).map(|_| Some((map.address()?, Some(map.word()?).filter(|&s| s != u32::MAX))));
    Some(spread(&tries, &places.collect::<Option<Vec<_>>>()?))
}

/// Those of an x86 function, which names its handler where it begins and writes its state to the
/// stack as it goes.
pub fn narrow(bytes: &dyn Fn(u64, &mut [u8]) -> usize, function: u64, code: &[u8]) -> Option<Vec<Catch>> {
    fn all(code: &[u8], ip: u64) -> impl Iterator<Item = Instruction> {
        Decoder::with_ip(32, code, ip, DecoderOptions::NONE).into_iter()
    }
    // It is pushed, or given to a helper that does so.
    let named = |i: &Instruction| i.op_kinds().last() == Some(OpKind::Immediate32) && (i.mnemonic() == Mnemonic::Push || i.mnemonic() == Mnemonic::Mov && i.op0_register() == Register::EAX);
    let (tries, ..) = all(code, function).take(12).filter(named).find_map(|i| {
        let mut there = [0; 64];
        let n = bytes(i.immediate32() as u64, &mut there);
        let info = all(&there[..n], 0).take_while(|i| i.mnemonic() != Mnemonic::Jmp).filter(named).last()?;
        plain(Reader { bytes, base: 0, at: info.immediate32() as u64 }, false)
    })?;
    let writes = all(code, function).filter(|i| {
        i.op0_kind() == OpKind::Memory && i.memory_base() == Register::EBP && i.memory_index() == Register::None && i.memory_displacement32() as i32 == -4
    });
    let places: Vec<_> = writes.filter_map(|i| match i.op1_kind() {
        OpKind::Immediate32 | OpKind::Immediate8 | OpKind::Immediate8to32 if matches!(i.mnemonic(), Mnemonic::Mov | Mnemonic::Or) => {
            let state = if i.op1_kind() == OpKind::Immediate32 { i.immediate32() } else { i.immediate(1) as i8 as i32 as u32 };
            Some((i.next_ip(), Some(state).filter(|&s| s != u32::MAX)))
        }
        _ => None,
    }).collect();
    let mut out = spread(&tries, &places);
    // What catches comes behind that in the same function.
    for (part, at) in &mut out {
        part.end = at.iter().copied().filter(|&at| at > part.start).fold(part.end, u64::min);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tables at 0, for a function that begins 0x100 behind the base of the image.
    fn read(tables: &[u8], new: bool) -> Option<Vec<Catch>> {
        let bytes = |va: u64, out: &mut [u8]| {
            let there = tables.get(va.saturating_sub(0x4000) as usize..).unwrap_or_default();
            let n = there.len().min(out.len());
            out[..n].copy_from_slice(&there[..n]);
            n
        };
        wide(&bytes, 0x4000, 0x4100, 0x4000, new)
    }

    #[test]
    fn both_kinds_of_tables() {
        // States 0 and 1 are watched, 1 by another one within. The function is in 0, 1, 0, none, 2.
        let words = [
            4, 0x1993_0522, 3, 0, 2, 44, 5, 124, 0, 0, 0, // 44:
            1, 1, 2, 1, 84, 0, 1, 2, 2, 84, // 84:
            0, 0, 0, 0x800, 0, 0, 0, 0, 0x900, 0, // 124:
            0x110, 0, 0x120, 1, 0x130, 0, 0x140, u32::MAX, 0x150, 2,
        ];
        let plain: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!(read(&plain, false).unwrap(), [(0x4120..0x4130, vec![0x4800]), (0x4110..0x4140, vec![0x4800, 0x4900])]);
        // Cut off anywhere it is no table, and none is one without its version.
        assert!((0..plain.len()).all(|n| read(&plain[..n], false).is_none()));
        assert!(read(&[4, 0, 0, 0, 9, 9, 9, 9], false).is_none());

        // The same way packed, with the function in pieces: this one is in no state, 0, and none.
        let mut packed = vec![4, 0, 0, 0, 0x12];
        packed.extend([13u32, 40].iter().flat_map(|w| w.to_le_bytes()));
        // One part, states 0 to 0, up to 1; its handler has everything that one can have.
        packed.extend([2, 0, 0, 2, 21, 0, 0, 0, 2, 0x2F, 0x81, 2, 1, 1, 1, 1, 6]);
        packed.extend(0x800u32.to_le_bytes().iter().chain(&[1, 1, 1, 1]).chain(&[2, 2, 2, 2]));
        packed.resize(40, 0);
        packed.extend([4].iter().chain(&0x999u32.to_le_bytes()).chain(&[0; 4]).chain(&0x100u32.to_le_bytes()).chain(&57u32.to_le_bytes()));
        assert_eq!(packed.len(), 57);
        // 0x10 on, 0x90 on in two bytes, and 5 on.
        packed.extend([6, 0x20, 0, 0x41, 0x02, 2, 10, 0]);
        assert_eq!(read(&packed, true).unwrap(), [(0x41A0..0x41A5, vec![0x4800])]);
        assert!((0..packed.len()).all(|n| read(&packed[..n], true).is_none()));
    }
}
