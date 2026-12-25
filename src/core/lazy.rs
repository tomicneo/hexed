//! A flat run of bytes that is fetched in blocks the first time each one is looked at.
//!
//! Makes slow or huge sources, such as another program's memory, look like a loaded file.
use memmap2::MmapRaw;
use std::{
    io,
    ops::Range,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering::*},
    },
};

const BLOCK: usize = 4096;
/// Blocks fetched together at most, so that one large request cannot hold up the others for long.
const RUN: usize = 1024;

type Fetch = dyn Fn(u64, &mut [u8]) + Send + Sync;

pub struct Lazy {
    /// Anonymous memory: the system only backs the pages that get written.
    map: MmapRaw,
    len: usize,
    ready: Vec<AtomicBool>,
    filling: Mutex<()>,
    fetch: Box<Fetch>,
}

impl Lazy {
    /// `fetch` is given an offset and zeroed bytes to fill. What it cannot read stays zero.
    pub fn new(len: u64, fetch: impl Fn(u64, &mut [u8]) + Send + Sync + 'static) -> io::Result<Self> {
        let len = usize::try_from(len).map_err(io::Error::other)?;
        let map = memmap2::MmapOptions::new().len(len.max(1)).map_anon()?.into();
        let ready = (0..len.div_ceil(BLOCK)).map(|_| AtomicBool::new(false)).collect();
        Ok(Self { map, len, ready, filling: Mutex::new(()), fetch: Box::new(fetch) })
    }

    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, range: Range<usize>) -> &[u8] {
        assert!(range.start <= range.end && range.end <= self.len, "{range:?} is outside 0..{}", self.len);
        if range.is_empty() {
            return &[];
        }
        let blocks = range.start / BLOCK..range.end.div_ceil(BLOCK);
        let mut at = blocks.start;
        while let Some(i) = (at..blocks.end).find(|&i| !self.ready[i].load(Acquire)) {
            at = self.fill(i, blocks.end);
        }
        // SAFETY: the range is inside the mapping, which lives as long as `self`. Every block in
        // it is ready, and a ready block is never written again.
        unsafe { std::slice::from_raw_parts(self.map.as_ptr().add(range.start), range.len()) }
    }

    /// Fetch missing blocks from `first` on, and return the one to continue at.
    fn fill(&self, first: usize, end: usize) -> usize {
        let _one = self.filling.lock().unwrap_or_else(PoisonError::into_inner);
        if self.ready[first].load(Acquire) {
            return first + 1;
        }
        let end = (first..end.min(first + RUN)).find(|&i| self.ready[i].load(Acquire)).unwrap_or(end.min(first + RUN));
        let bytes = first * BLOCK..(end * BLOCK).min(self.len);
        // SAFETY: inside the mapping. None of these blocks is ready, so no shared slice covers
        // them, and the lock keeps other writers out.
        let out = unsafe { std::slice::from_raw_parts_mut(self.map.as_mut_ptr().add(bytes.start), bytes.len()) };
        (self.fetch)(bytes.start as u64, out);
        self.ready[first..end].iter().for_each(|r| r.store(true, Release));
        end
    }

    /// Ranges fetched so far.
    pub fn seen(&self) -> Vec<Range<u64>> {
        let mut out: Vec<Range<u64>> = vec![];
        for (i, _) in self.ready.iter().enumerate().filter(|r| r.1.load(Acquire)) {
            let r = (i * BLOCK) as u64..((i + 1) * BLOCK).min(self.len) as u64;
            match out.last_mut() {
                Some(l) if l.end == r.start => l.end = r.end,
                _ => out.push(r),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::AtomicUsize};

    fn at(i: usize) -> u8 {
        (i.wrapping_mul(2654435761) >> 7) as u8
    }

    #[test]
    fn fetches_each_block_once_even_when_threads_race() {
        let fetched = Arc::new(AtomicUsize::new(0));
        let f = fetched.clone();
        let len = 5_000_001;
        let l = Lazy::new(len as u64, move |o, out| {
            f.fetch_add(out.len(), SeqCst);
            out.iter_mut().enumerate().for_each(|(i, b)| *b = at(o as usize + i));
        })
        .unwrap();
        assert_eq!(l.get(10_000..10_010), (10_000..10_010).map(at).collect::<Vec<_>>());
        assert_eq!(fetched.load(SeqCst), BLOCK);
        assert_eq!(l.seen(), [8192..12288]);
        std::thread::scope(|s| {
            for t in 0..8 {
                let l = &l;
                s.spawn(move || {
                    for k in 0..400 {
                        let a = (k * 7919 * (t + 1)) % (len - 9000);
                        let r = l.get(a..a + 9000);
                        assert!(r.iter().enumerate().all(|(i, &b)| b == at(a + i)));
                    }
                });
            }
        });
        assert!(l.get(0..len).iter().enumerate().all(|(i, &b)| b == at(i)));
        assert_eq!(fetched.load(SeqCst), len);
    }

    #[test]
    fn empty_is_fine() {
        let l = Lazy::new(0, |_, _| panic!("nothing to fetch")).unwrap();
        assert!(l.is_empty() && l.get(0..0).is_empty() && l.seen().is_empty());
    }
}
