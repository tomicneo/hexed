//! Names of inlined functions. They stand in the two largest tables of a PDB, of which only a few
//! records are needed, so these are read out of the file one by one.
use super::module::Bytes;
use crate::re::sym::debug::compact;

/// Where a stream lies in the file.
struct Stream {
    /// Size of a block.
    block: usize,
    size: usize,
    blocks: Vec<u32>,
}

fn words(b: &[u8]) -> Vec<u32> {
    b.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect()
}

impl Stream {
    fn new(data: &[u8], number: usize) -> Option<Self> {
        let head = words(data.strip_prefix(b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0")?.get(..24)?);
        let (block, size, map) = (head[0] as usize, head[3] as usize, head[5] as usize);
        if !block.is_power_of_two() || !(512..=1 << 16).contains(&block) || size > data.len() {
            return None;
        }
        // The list of all streams is one itself.
        let list = data.get(map.checked_mul(block)?..)?.get(..size.div_ceil(block) * 4)?;
        let all = Self { block, size, blocks: words(list) };
        let sizes = words(&all.read(data, 4, *words(&all.read(data, 0, 4)?).first()? as usize * 4)?);
        // A size of -1 is a stream that was deleted.
        let blocks = |size: u32| if size == u32::MAX { 0 } else { (size as usize).div_ceil(block) };
        let at = 4 + 4 * (sizes.len() + sizes.get(..number)?.iter().map(|s| blocks(*s)).sum::<usize>());
        let size = *sizes.get(number)?;
        (size as usize <= data.len()).then_some(())?;
        Some(Self { block, size: size as usize, blocks: words(&all.read(data, at, blocks(size) * 4)?) })
    }

    fn read(&self, data: &[u8], at: usize, len: usize) -> Option<Vec<u8>> {
        (at.checked_add(len)? <= self.size).then_some(())?;
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let here = at + out.len();
            let start = *self.blocks.get(here / self.block)? as usize * self.block + here % self.block;
            let n = (self.block - here % self.block).min(len - out.len());
            out.extend_from_slice(data.get(start..start + n)?);
        }
        Some(out)
    }
}

/// A table of records by number.
struct Items {
    stream: Stream,
    /// Where the first record is.
    start: usize,
    /// Number and place of a record every eight kilobytes, which linkers note down.
    marks: Vec<[u32; 2]>,
}

impl Items {
    fn new(data: &[u8], number: usize) -> Option<Self> {
        let stream = Stream::new(data, number)?;
        let head = stream.read(data, 0, 56)?;
        let hash = Stream::new(data, u16::from_le_bytes([head[20], head[21]]) as usize)?;
        let head = words(&head);
        let marks = words(&hash.read(data, head[10] as usize, head[11] as usize)?);
        Some(Self { stream, start: head[1] as usize, marks: marks.as_chunks().0.to_vec() })
    }

    /// The kind of a record and what follows it.
    fn get(&self, data: &[u8], number: u32) -> Option<(u16, Vec<u8>)> {
        let i = self.marks.partition_point(|m| m[0] <= number);
        let [first, at] = *self.marks.get(i.checked_sub(1)?)?;
        let at = self.start + at as usize;
        let end = self.marks.get(i).map_or(self.stream.size, |m| self.start + m[1] as usize);
        // The record that goes over the eight kilobytes can be as long as they come.
        let some = self.stream.read(data, at, end.checked_sub(at)?.min(1 << 17))?;
        let mut b = Bytes(&some);
        for _ in first..number {
            let len = b.u16()?;
            b.take(len as usize)?;
        }
        let len = b.u16()?;
        let mut b = Bytes(b.take(len as usize)?);
        Some((b.u16()?, b.0.to_vec()))
    }
}

pub struct Names {
    ids: Items,
    types: Items,
}

impl Names {
    pub fn new(data: &[u8]) -> Option<Self> {
        Some(Self { ids: Items::new(data, 4)?, types: Items::new(data, 2)? })
    }

    /// The name of a function with the namespace or class it is in.
    pub fn of(&self, data: &[u8], number: u32) -> Option<String> {
        let (kind, own) = self.ids.get(data, number)?;
        let mut b = Bytes(&own);
        let (outer, _, name) = (b.u32()?, b.u32()?, b.text()?);
        let outer = match kind {
            // LF_FUNC_ID in an LF_STRING_ID
            0x1601 => self.ids.get(data, outer).filter(|s| s.0 == 0x1605).and_then(|(_, b)| Bytes(b.get(4..)?).text()),
            // LF_MFUNC_ID in an LF_CLASS, LF_STRUCTURE, LF_INTERFACE or, with less in front, LF_UNION
            0x1602 => self.types.get(data, outer).and_then(|(kind, b)| {
                let mut b = Bytes(b.get(match kind {
                    0x1504 | 0x1505 | 0x1519 => 16,
                    0x1506 => 8,
                    _ => return None,
                }..)?);
                b.number().and(b.text())
            }),
            _ => return None,
        };
        Some(compact(&outer.map_or(name.clone(), |o| format!("{o}::{name}"))))
    }
}
