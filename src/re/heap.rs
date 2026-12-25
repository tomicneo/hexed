//! Which heap block an address belongs to, from the heap's own headers.
//!
//! The NT heap lays its blocks end to end in segments, each with a header that says how long it is.
//! Small ones of the same size share a larger block, whose own header says where they are. The heap
//! of newer Windows programs, the segment heap, hides its bookkeeping. There only a logged call of
//! the allocator tells.
use super::evidence::Evidence;
use crate::dbg::{Memory, RegionKind, moment::Moment};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Block {
    In { start: u64, size: u64, free: bool },
    /// In a heap whose bookkeeping cannot be read.
    Unknown,
}

const NT: u32 = 0xFFEE_FFEE;
const SEGMENT: u32 = 0xDDEE_DDEE;
/// Stands in a block that is shared by small ones.
const SHARED: u32 = 0xF0E0_D0C0;
const PAGE: u64 = 0x1000;
/// Read at once. Large free blocks are passed over, so more would mostly be for nothing.
const WINDOW: u64 = 64 << 10;
/// Large blocks looked at to find the heap they belong to.
const LARGE: usize = 10_000;

/// Where things are, which depends on the width of the program. `HEAP`, `HEAP_SEGMENT` and
/// `HEAP_ENTRY` in `types/win32/nt.h` are the same as a whole.
struct Layout {
    ptr: u64,
    /// Bytes of a header, and what sizes are counted in.
    header: u64,
    signature: u64,
    /// In a segment: its heap, the first block and the end.
    heap: u64,
    first: u64,
    last: u64,
    /// In a heap: what headers are mixed with, and whether they are.
    mask: u64,
    encoding: u64,
    /// In a shared block: its signature, the bits that say what is in use, and their number.
    shared: u64,
    bits: u64,
    /// In what describes a shared block: how large each small one is.
    each: u64,
    /// From the end of a block: how much of it was not asked for, if that is a lot.
    more: i64,
    /// In a block of its own: the size, and how much stands before what the program got.
    own_size: u64,
    own: u64,
}

const WIDE: Layout = Layout { ptr: 8, header: 16, signature: 0x10, heap: 0x28, first: 0x40, last: 0x48, mask: 0x7C, encoding: 0x88, shared: 0x14, bits: 0x20, each: 0x24, more: 0, own_size: 0x20, own: 0x40 };
const NARROW: Layout = Layout { ptr: 4, header: 8, signature: 8, heap: 0x18, first: 0x24, last: 0x28, mask: 0x4C, encoding: 0x50, shared: 0xC, bits: 0x14, each: 0x14, more: -4, own_size: 0x10, own: 0x20 };

/// What a header says.
#[derive(Clone, Copy)]
struct Entry {
    /// With the header.
    size: u64,
    busy: bool,
    /// Bytes at the end, and of the header, that the program did not ask for.
    unused: u8,
}

struct Heap<'a> {
    m: &'a Moment,
    l: &'static Layout,
    encoding: [u8; 8],
}

fn number(m: &Moment, va: u64, size: u64) -> Option<u64> {
    let mut b = [0; 8];
    let n = size as usize;
    (m.read(va, &mut b[..n]) == n).then(|| u64::from_le_bytes(b))
}

impl Layout {
    /// A block goes on in the part of the header behind it that is not used, so every address there
    /// belongs to the one before.
    fn over(&self) -> u64 {
        self.header - 8
    }
}

impl<'a> Heap<'a> {
    fn new(m: &'a Moment, l: &'static Layout, at: u64) -> Option<Self> {
        let mixed = number(m, at + l.mask, 4)? != 0;
        let encoding = if mixed { number(m, at + l.encoding, 8)? } else { 0 };
        Some(Self { m, l, encoding: encoding.to_le_bytes() })
    }

    /// `None` if this is no header. `b` are its last 8 bytes.
    fn entry(&self, b: [u8; 8]) -> Option<Entry> {
        let b: [u8; 8] = std::array::from_fn(|i| b[i] ^ self.encoding[i]);
        let size = u16::from_le_bytes([b[0], b[1]]) as u64 * self.l.header;
        (b[0] ^ b[1] ^ b[2] == b[3] && size > 0).then_some(Entry { size, busy: b[2] & 1 != 0, unused: b[7] })
    }

    /// Go through the blocks of a segment, as each is found from the one before, until `f` has
    /// what it wants.
    fn walk<T>(&self, segment: u64, mut f: impl FnMut(u64, Entry) -> Option<T>) -> Option<T> {
        let l = self.l;
        let mut at = number(self.m, segment + l.first, l.ptr)?;
        let end = number(self.m, segment + l.last, l.ptr)?;
        if at < segment || end < at {
            return None;
        }
        let (mut b, mut from) = (vec![], at);
        while at < end {
            let mut i = (at - from) as usize;
            if i + 16 > b.len() {
                (from, i) = (at, 0);
                b.resize((end - at).min(WINDOW) as usize, 0);
                let n = self.m.read(at, &mut b);
                b.truncate(n);
            }
            let e = self.entry(*b.get(i + l.header as usize - 8..)?.first_chunk()?)?;
            if let Some(found) = f(at, e) {
                return Some(found);
            }
            at += e.size;
            if at.is_multiple_of(PAGE) && self.m.region_at(at).is_none() {
                // Pages given back to Windows. Blocks go on where there is memory again.
                at = self.m.view.regions.iter().map(|r| r.range.start).find(|s| *s >= at)?;
            }
        }
        None
    }

    /// Where the first small block of a shared one is, how large each is, and how many there are.
    fn small(&self, shared: u64) -> Option<(u64, u64, u64)> {
        let l = self.l;
        if number(self.m, shared + l.shared, 4)? as u32 != SHARED {
            return None;
        }
        let about = number(self.m, shared, l.ptr)?;
        let each = number(self.m, about + l.each, 2)? * l.header;
        let count = number(self.m, shared + l.bits, l.ptr)?;
        // The bits are followed by the first header, whose beginning belongs to nobody.
        let first = (shared + l.bits + 2 * l.ptr + count.div_ceil(8 * l.ptr) * l.ptr + l.over()).next_multiple_of(l.header);
        (each > 0 && (1..=0x10000).contains(&count)).then_some((first, each, count))
    }

    fn nth(&self, shared: u64, (first, each, _): (u64, u64, u64), i: u64) -> Option<Block> {
        let l = self.l;
        let at = first + i * each;
        let unused = number(self.m, at + l.header - 1, 1)? as u8;
        let busy = number(self.m, shared + l.bits + 2 * l.ptr + i / 8, 1)? >> (i % 8) & 1 != 0;
        (unused & 0x80 != 0).then(|| self.block(at, Entry { size: each, busy, unused: unused & 0x7F }))
    }

    fn block(&self, at: u64, e: Entry) -> Block {
        // Of a header only 8 bytes are lost, see `Layout::over`.
        let unused = match e.unused as u64 & 0x3F {
            _ if !e.busy => 8,
            // More than fits stands behind the block.
            0x3F => number(self.m, (at + e.size).wrapping_add_signed(self.l.more), 4).unwrap_or(8),
            n => n,
        };
        let size = e.size.saturating_sub(unused);
        Block::In { start: at + self.l.header, size, free: !e.busy }
    }
}

/// The block that holds an address of the program, or its header does. `None` outside every heap.
pub fn whose(ev: &Evidence, va: u64) -> Option<Block> {
    match inside(ev.moment?, va) {
        None | Some(Block::Unknown) if let Some((start, size)) = ev.journal.block(va) => Some(Block::In { start, size, free: false }),
        b => b,
    }
}

/// The same from the heap's own headers alone.
pub fn inside(m: &Moment, va: u64) -> Option<Block> {
    let l = layout(m);
    match m.region_at(va)?.kind {
        RegionKind::Heap => Some(in_segment(m, l, va).unwrap_or(Block::Unknown)),
        RegionKind::Private => alone(m, l, va),
        _ => None,
    }
}

/// Where the blocks in use begin that are as long as this, `many` at most.
pub fn like(m: &Moment, size: u64, many: usize) -> Vec<u64> {
    let mut out = vec![];
    blocks(m, |b| {
        if let Block::In { start, size: n, free: false } = b
            && n == size
        {
            out.push(start);
        }
        (out.len() >= many).then_some(())
    });
    out
}

/// Leave out the places that lie in freed blocks. They have to be sorted.
pub fn living(m: &Moment, places: &mut Vec<u64>) {
    let mut gone = vec![false; places.len()];
    blocks(m, |b| {
        if let Block::In { start, size, free: true } = b {
            let from = places.partition_point(|p| *p < start);
            places[from..].iter().zip(&mut gone[from..]).take_while(|p| *p.0 < start + size).for_each(|p| *p.1 = true);
        }
        None
    });
    let mut gone = gone.into_iter();
    places.retain(|_| !gone.next().unwrap_or_default());
}

/// Every block of every NT heap, the small ones each on its own, until `f` has enough.
fn blocks(m: &Moment, mut f: impl FnMut(Block) -> Option<()>) {
    let l = layout(m);
    for r in m.view.regions.iter().filter(|r| r.kind == RegionKind::Heap) {
        let s = r.range.start;
        if number(m, s + l.signature, 4) != Some(NT as u64) {
            continue;
        }
        let Some(heap) = number(m, s + l.heap, l.ptr).and_then(|h| Heap::new(m, l, h)) else { continue };
        let full = heap.walk(s, |at, e| match heap.small(at + l.header).filter(|_| e.busy) {
            Some(all) => (0..all.2).filter_map(|i| heap.nth(at + l.header, all, i)).find_map(&mut f),
            None => f(heap.block(at, e)),
        });
        if full.is_some() {
            break;
        }
    }
}

fn layout(m: &Moment) -> &'static Layout {
    if m.view.arch.ptr_size() == 8 { &WIDE } else { &NARROW }
}

/// Where the segment around `va` begins, if it is one of an NT heap.
fn segment(m: &Moment, l: &Layout, va: u64) -> Option<u64> {
    let before = m.view.regions.partition_point(|r| r.range.start <= va);
    // Parts of a segment can have been given back, so its start may be some regions away.
    let starts = m.view.regions[..before].iter().rev().take_while(|r| r.kind == RegionKind::Heap);
    let found = starts.map(|r| r.range.start).find_map(|at| Some((at, number(m, at + l.signature, 4)? as u32)).filter(|s| s.1 == NT || s.1 == SEGMENT))?;
    let end = || number(m, found.0 + l.last, l.ptr);
    (found.1 == NT && va < end()?).then_some(found.0)
}

fn in_segment(m: &Moment, l: &'static Layout, va: u64) -> Option<Block> {
    let segment = segment(m, l, va)?;
    let heap = Heap::new(m, l, number(m, segment + l.heap, l.ptr)?)?;
    let (at, e) = heap.walk(segment, |at, e| (va < at + e.size + l.over()).then_some((at, e)))?;
    let shared = at + l.header;
    match heap.small(shared).filter(|_| e.busy) {
        Some(all) => heap.nth(shared, all, (va.checked_sub(all.0 + l.over())? / all.1).min(all.2 - 1)),
        None => (va >= at + l.over()).then(|| heap.block(at, e)),
    }
}

/// A large block, which has memory of its own and hangs in a list of the heap.
fn alone(m: &Moment, l: &'static Layout, va: u64) -> Option<Block> {
    let r = m.region_at(va)?;
    let at = r.range.start;
    let next = number(m, at, l.ptr)?;
    // Whatever begins with such a list is a large block, if the list leads to a heap.
    if number(m, next.checked_add(l.ptr)?, l.ptr)? != at {
        return None;
    }
    let mut node = next;
    let heap = (0..LARGE).find_map(|_| {
        if m.region_at(node)?.kind == RegionKind::Heap {
            return Some(segment(m, l, node));
        }
        node = number(m, node, l.ptr)?;
        (node == at).then_some(None)
    })??;
    let heap = Heap::new(m, l, heap)?;
    let size = number(m, at + l.own_size, l.ptr)?;
    let b: [u8; 8] = std::array::from_fn(|i| number(m, at + l.own - 8 + i as u64, 1).unwrap_or(0) as u8 ^ heap.encoding[i]);
    // Its header counts what was not asked for, rather than how long it is.
    let unused = u16::from_le_bytes([b[0], b[1]]) as u64;
    Some(Block::In { start: at + l.own, size: size.checked_sub(unused.max(l.own))?, free: false })
}
