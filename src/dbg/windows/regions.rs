//! What memory there is, and what it is used for.
use super::memory::Remote;
use crate::dbg::{Region, RegionKind};
use std::{collections::HashMap, ops::Range};
use windows_sys::Win32::System::Memory::*;

#[derive(Default)]
pub struct Regions {
    /// Whether the allocation at an address is a heap, and the size it was judged by.
    heaps: HashMap<u64, (bool, u64)>,
}

impl Regions {
    /// What the memory at one address is right now.
    pub fn at(&mut self, remote: &Remote, mut stacks: impl Iterator<Item = Range<u64>>, va: u64) -> Option<Region> {
        let m = remote.query(va).filter(|m| m.State == MEM_COMMIT)?;
        let base = m.AllocationBase as u64;
        let kind = match m.Type {
            MEM_IMAGE => RegionKind::Image,
            MEM_MAPPED => RegionKind::Mapped,
            _ if stacks.any(|s| s.contains(&va)) => RegionKind::Stack,
            _ if self.heaps.entry(base).or_insert_with(|| (is_heap(remote, base), 0)).0 => RegionKind::Heap,
            _ => RegionKind::Private,
        };
        Some(region(&m, kind))
    }

    /// All committed memory, sorted by address. `stacks` must be sorted.
    pub fn walk(&mut self, remote: &Remote, stacks: &[Range<u64>]) -> Vec<Region> {
        let mut out = vec![];
        let mut heaps = HashMap::with_capacity(self.heaps.len());
        let mut va = 0;
        while let Some(m) = remote.query(va) {
            let start = m.BaseAddress as u64;
            let Some(end) = start.checked_add(m.RegionSize as u64).filter(|e| *e > va) else { break };
            if m.State == MEM_COMMIT {
                let kind = match m.Type {
                    MEM_IMAGE => RegionKind::Image,
                    MEM_MAPPED => RegionKind::Mapped,
                    _ if stack(stacks, start) => RegionKind::Stack,
                    _ => {
                        let base = m.AllocationBase as u64;
                        let heap = match (heaps.get(&base), self.heaps.get(&base)) {
                            (Some(h), _) => *h,
                            // A heap says so from the start; look again only if the memory changed.
                            (None, Some(h)) if start != base || h.1 == m.RegionSize as u64 => *h,
                            _ => (start == base && is_heap(remote, base), m.RegionSize as u64),
                        };
                        heaps.insert(base, heap);
                        if heap.0 { RegionKind::Heap } else { RegionKind::Private }
                    }
                };
                out.push(region(&m, kind));
            }
            va = end;
        }
        self.heaps = heaps;
        out
    }
}

pub fn stack(stacks: &[Range<u64>], va: u64) -> bool {
    let i = stacks.partition_point(|s| s.start <= va);
    i > 0 && va < stacks[i - 1].end
}

pub fn region(m: &MEMORY_BASIC_INFORMATION, kind: RegionKind) -> Region {
    let p = m.Protect;
    let start = m.BaseAddress as u64;
    Region {
        range: start..start + m.RegionSize as u64,
        kind,
        read: p & PAGE_NOACCESS == 0,
        write: p & (PAGE_READWRITE | PAGE_WRITECOPY | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY) != 0,
        exec: p & (PAGE_EXECUTE | PAGE_EXECUTE_READ | PAGE_EXECUTE_READWRITE | PAGE_EXECUTE_WRITECOPY) != 0,
        guard: p & PAGE_GUARD != 0,
    }
}

/// Segments of both heap kinds carry a signature near their start.
fn is_heap(remote: &Remote, base: u64) -> bool {
    const SIGNATURES: [u32; 2] = [0xFFEE_FFEE, 0xDDEE_DDEE];
    remote.array::<20>(base).is_some_and(|b| [8, 16].iter().any(|&i| SIGNATURES.contains(&u32::from_le_bytes(b[i..i + 4].try_into().unwrap()))))
}
