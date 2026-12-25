//! Bytes that move while the program runs, and the glow of those that just changed.
use super::{
    anim,
    doc::Doc,
    look::{Look, Phase},
    widgets::overlaps,
};
use crate::dbg::{Region, SharedMemory};
use eframe::egui::{Context, Id};
use std::{
    borrow::Cow,
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

/// How often the program is looked at.
const EVERY: Duration = Duration::from_millis(100);
/// Seconds until a byte that changes all the time shines again.
const AGAIN: f64 = 1.0;
/// Seconds after which bytes that nobody asked for again are off screen.
const GONE: f64 = 2.0;
/// The most that is read again for one view.
const MOST: u64 = 0x1_0000;

/// What is remembered to notice bytes that move, as `Doc::moving`.
#[derive(Default)]
pub struct State {
    /// Sorted ranges that changed by themselves, and when. The grid lets them shine like `View::flashes`.
    pub glows: Vec<(Range<u64>, f64)>,
    /// What is on screen, by the view that shows it.
    seen: HashMap<Id, Seen>,
    /// Asks for a frame as soon as any of it differs. Dropped, it ends.
    watch: Option<Arc<Watch>>,
    /// Since the last frame.
    drawn: bool,
}

struct Seen {
    range: Range<u64>,
    bytes: Vec<u8>,
    /// Addresses from which on less could be read than is shown, and how much that was.
    short: Vec<(u64, usize)>,
    at: f64,
}

/// Compares what is on screen with the program, on a thread of its own. Dropped, it ends.
pub(super) struct Watch {
    memory: SharedMemory,
    /// Addresses with the bytes shown there, and how many of those could be read.
    shown: Mutex<Vec<(u64, Vec<u8>, usize)>>,
    fresh: Mutex<Vec<Fresh>>,
}

/// The bytes of a range that differ from those shown, and how many of them could be read. The rest are
/// those that were shown.
pub(super) struct Fresh {
    pub va: u64,
    pub bytes: Vec<u8>,
    #[allow(dead_code, reason = "filled in by the parts")]
    pub readable: usize,
}

impl Watch {
    /// What is on screen now, with the bytes shown and how many of them were readable. Call it at each
    /// drawing.
    pub(super) fn show(&self, ranges: Vec<(u64, Vec<u8>, usize)>) {
        let mut shown = self.shown.lock().unwrap();
        self.fresh.lock().unwrap().retain(|f| ranges.iter().any(|r| r.0 == f.va));
        *shown = ranges;
    }

    /// What has changed since it was asked last.
    pub(super) fn fresh(&self) -> Vec<Fresh> {
        std::mem::take(&mut *self.fresh.lock().unwrap())
    }

    /// Look at all of it once. Returns whether anything is not as it is shown. From then on that counts as
    /// shown, so each change is told once, whether or not a frame is drawn.
    fn look(&self) -> bool {
        // Nothing waits for the program while it is read.
        let shown = self.shown.lock().unwrap().clone();
        let mut news = false;
        for old in shown {
            let mut bytes = old.1.clone();
            let readable = self.memory.read(old.0, &mut bytes).min(bytes.len());
            bytes[readable..].copy_from_slice(&old.1[readable..]);
            if (&bytes, readable) == (&old.1, old.2) {
                continue;
            }
            let mut shown = self.shown.lock().unwrap();
            // Something else may be on screen by now. That is compared the next time.
            let Some(e) = shown.iter_mut().find(|e| **e == old) else { continue };
            (e.1, e.2) = (bytes.clone(), readable);
            let mut fresh = self.fresh.lock().unwrap();
            // Two views may show the same place, and the longer range says more.
            if fresh.iter().all(|f| f.va != old.0 || f.bytes.len() <= bytes.len()) {
                fresh.retain(|f| f.va != old.0);
                fresh.push(Fresh { va: old.0, bytes, readable });
            }
            news = true;
        }
        news
    }
}

/// Watch what is given to `Watch::show`, and ask for a frame when any of it changes.
pub(super) fn watch(ctx: &Context, memory: SharedMemory) -> Arc<Watch> {
    let w = Arc::new(Watch { memory, shown: Default::default(), fresh: Default::default() });
    let (weak, ctx): (Weak<Watch>, _) = (Arc::downgrade(&w), ctx.clone());
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(EVERY);
            let Some(w) = weak.upgrade() else { return };
            if w.look() {
                ctx.request_repaint();
            }
        }
    });
    w
}

/// Once a frame, before anything is drawn. What nobody saw in the last one is not watched any more, or it
/// would ask for frames as long as it moves.
pub(super) fn tend(doc: &mut Doc) {
    if !std::mem::take(&mut doc.moving.drawn) {
        doc.moving.watch = None;
    }
}

/// While the program runs, read what the view `id` shows at `range` again. Other frames are drawn only
/// when something of it differs. Called by each view that shows bytes of the program, as it draws them
/// with [`bytes`]. Returns whether anything changed.
pub fn tick(ctx: &Context, doc: &mut Doc, look: &Look, id: Id, range: Range<u64>) -> bool {
    let (Some(live), Some(m), Phase::Running) = (&doc.live, look.moment, look.phase) else {
        // The bytes of the stop are those of the document again, also if nobody watched them any more.
        if !doc.moving.seen.is_empty() {
            doc.moving = State::default();
        }
        return false;
    };
    let now = ctx.input(|i| i.time);
    let range = range.start..range.end.min(doc.buffer.len()).min(range.start + MOST);
    let layout = live.layout.clone();
    let s = &mut doc.moving;
    s.drawn = true;
    let mut new = match s.seen.remove(&id) {
        Some(old) if old.range == range => old.bytes,
        _ => doc.buffer.view().slice(range.clone()).into_owned(),
    };
    let (mut changed, mut short) = (vec![], vec![]);
    for (offset, part) in layout.parts() {
        let part = *offset..*offset + (part.range.end - part.range.start);
        let (a, b) = (range.start.max(part.start), range.end.min(part.end));
        let Some(va) = layout.address(a).filter(|_| a < b) else { continue };
        let was = &mut new[(a - range.start) as usize..(b - range.start) as usize];
        let mut is = was.to_vec();
        // What cannot be read any more stays as it was.
        let n = m.memory.read(va, &mut is).min(is.len());
        if n < is.len() {
            short.push((va, n));
        }
        for (i, (was, is)) in was.iter_mut().zip(&is[..n]).enumerate().filter(|(_, (was, is))| was != is) {
            *was = *is;
            let at = a + i as u64;
            match changed.last_mut() {
                Some(Range { end, .. }) if *end == at => *end += 1,
                _ => changed.push(at..at + 1),
            }
        }
    }
    s.seen.insert(id, Seen { range, bytes: new, short, at: now });
    s.seen.retain(|_, e| now - e.at < GONE);
    s.glows.retain(|g| now - g.1 < AGAIN);
    let fresh: Vec<_> = changed.iter().filter(|r| !s.glows.iter().any(|g| overlaps(&g.0, r))).map(|r| (r.clone(), now)).collect();
    s.glows.extend(fresh);
    s.glows.sort_by_key(|g| g.0.start);

    if s.watch.as_ref().is_none_or(|w| !Arc::ptr_eq(&w.memory, &m.memory)) {
        s.watch = Some(watch(ctx, m.memory.clone()));
    }
    let parts = |e: &Seen| -> Vec<(u64, Vec<u8>, usize)> {
        let cut = |(o, p): &(u64, Region)| {
            let (a, b) = (e.range.start.max(*o), e.range.end.min(o + (p.range.end - p.range.start)));
            let va = p.range.start.checked_add(a.checked_sub(*o)?)?;
            let readable = e.short.iter().find(|s| s.0 == va).map_or(b.saturating_sub(a) as usize, |s| s.1);
            (a < b).then(|| (va, e.bytes[(a - e.range.start) as usize..(b - e.range.start) as usize].to_vec(), readable))
        };
        layout.parts().iter().filter_map(cut).collect()
    };
    if let Some(w) = &s.watch {
        // It has just read everything itself.
        w.fresh();
        w.show(s.seen.values().flat_map(parts).collect());
    }
    !changed.is_empty()
}

/// The bytes in `r` as they are now: those of the document, with what moved since laid over them. What the
/// user changed stays.
pub fn bytes(doc: &Doc, r: Range<u64>) -> Cow<'_, [u8]> {
    let view = doc.buffer.view();
    let mut out = view.slice(r.clone());
    for e in doc.moving.seen.values().filter(|e| overlaps(&e.range, &r)) {
        let (a, b) = (e.range.start.max(r.start), e.range.end.min(r.start + out.len() as u64));
        if a >= b {
            continue;
        }
        let patched = view.patched_mask(a..b);
        let new = &e.bytes[(a - e.range.start) as usize..(b - e.range.start) as usize];
        let old = &mut out.to_mut()[(a - r.start) as usize..(b - r.start) as usize];
        for ((old, new), _) in old.iter_mut().zip(new).zip(patched).filter(|(_, p)| !p) {
            *old = *new;
        }
    }
    out
}

/// How strongly bytes that just changed still shine, from 1 to 0, for whoever shows them in another
/// form. Asks for the next frame while they do.
pub fn glow(ctx: &Context, doc: &Doc, r: &Range<u64>) -> f32 {
    if anim::reduced() {
        return 0.0;
    }
    let all = doc.view.flashes.iter().chain(&doc.moving.glows).filter(|g| overlaps(&g.0, r));
    all.map(|g| anim::decay(ctx, g.1, 0.9)).fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dbg::Memory;

    /// Two places of 8 bytes. Each has its bytes, and how many of them can be read.
    struct Fake(Mutex<[(u64, [u8; 8], usize); 2]>);

    impl Memory for Fake {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            let all = self.0.lock().unwrap();
            let Some((_, bytes, n)) = all.iter().find(|p| p.0 == va) else { return 0 };
            out[..*n].copy_from_slice(&bytes[..*n]);
            *n
        }
    }

    #[test]
    fn every_change_is_told_once() {
        let memory = Arc::new(Fake(Mutex::new([(0x1000, [1; 8], 8), (0x2000, [2; 8], 8)])));
        let w = Watch { memory: memory.clone(), shown: Default::default(), fresh: Default::default() };
        w.show(vec![(0x1000, vec![1; 8], 8), (0x2000, vec![2; 8], 8)]);
        assert!(!w.look());
        // One can no longer be read, and at the same time the other changes.
        *memory.0.lock().unwrap() = [(0x1000, [1; 8], 0), (0x2000, [3; 8], 8)];
        assert!(w.look());
        assert!(!w.look(), "that is known by now, also without a frame");
        let told: Vec<_> = w.fresh().into_iter().map(|f| (f.va, f.bytes, f.readable)).collect();
        assert_eq!(told, [(0x1000, vec![1; 8], 0), (0x2000, vec![3; 8], 8)]);
        assert!(w.fresh().is_empty());
        // Two changes before anybody asks are one, as they are last.
        for last in [4, 5] {
            memory.0.lock().unwrap()[1].1 = [last; 8];
            assert!(w.look());
        }
        assert_eq!(w.fresh().iter().map(|f| (f.va, f.bytes[0])).collect::<Vec<_>>(), [(0x2000, 5)]);
        // It comes back, and nobody looks at the other any more.
        *memory.0.lock().unwrap() = [(0x1000, [1; 8], 8), (0x2000, [6; 8], 8)];
        w.show(vec![(0x1000, vec![1; 8], 0)]);
        assert!(w.look());
        assert_eq!(w.fresh().iter().map(|f| (f.va, f.readable)).collect::<Vec<_>>(), [(0x1000, 8)]);
    }
}
