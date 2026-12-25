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
}

struct Seen {
    range: Range<u64>,
    bytes: Vec<u8>,
    at: f64,
}

struct Watch {
    memory: SharedMemory,
    /// Addresses with the bytes shown there.
    shown: Mutex<Vec<(u64, Vec<u8>)>>,
}

impl Watch {
    fn differs(&self) -> bool {
        // Nothing waits for the program while it is read.
        let shown = self.shown.lock().unwrap().clone();
        let mut now = vec![];
        shown.iter().any(|(va, was)| {
            now.clear();
            now.resize(was.len(), 0);
            let n = self.memory.read(*va, &mut now);
            now[..n] != was[..n]
        })
    }
}

fn start(ctx: &Context, memory: SharedMemory) -> Arc<Watch> {
    let w = Arc::new(Watch { memory, shown: Default::default() });
    let (weak, ctx): (Weak<Watch>, _) = (Arc::downgrade(&w), ctx.clone());
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(EVERY);
            let Some(w) = weak.upgrade() else { return };
            if w.differs() {
                // Said once. What is still on screen then says so as it is drawn.
                w.shown.lock().unwrap().clear();
                ctx.request_repaint();
            }
        }
    });
    w
}

/// While the program runs, read what the view `id` shows at `range` again. Other frames are drawn only
/// when something of it differs. Called by each view that shows bytes of the program, as it draws them
/// with [`bytes`]. Returns whether anything changed.
pub fn tick(ctx: &Context, doc: &mut Doc, look: &Look, id: Id, range: Range<u64>) -> bool {
    let (Some(live), Some(m), Phase::Running) = (&doc.live, look.moment, look.phase) else {
        // The bytes of the stop are those of the document again.
        if doc.moving.watch.is_some() {
            doc.moving = State::default();
        }
        return false;
    };
    let now = ctx.input(|i| i.time);
    let range = range.start..range.end.min(doc.buffer.len()).min(range.start + MOST);
    let layout = live.layout.clone();
    let s = &mut doc.moving;
    let mut new = match s.seen.remove(&id) {
        Some(old) if old.range == range => old.bytes,
        _ => doc.buffer.view().slice(range.clone()).into_owned(),
    };
    let mut changed = vec![];
    for (offset, part) in layout.parts() {
        let part = *offset..*offset + (part.range.end - part.range.start);
        let (a, b) = (range.start.max(part.start), range.end.min(part.end));
        let Some(va) = layout.address(a).filter(|_| a < b) else { continue };
        let was = &mut new[(a - range.start) as usize..(b - range.start) as usize];
        let mut is = was.to_vec();
        // What cannot be read any more stays as it was.
        let n = m.memory.read(va, &mut is).min(is.len());
        for (i, (was, is)) in was.iter_mut().zip(&is[..n]).enumerate().filter(|(_, (was, is))| was != is) {
            *was = *is;
            let at = a + i as u64;
            match changed.last_mut() {
                Some(Range { end, .. }) if *end == at => *end += 1,
                _ => changed.push(at..at + 1),
            }
        }
    }
    s.seen.insert(id, Seen { range, bytes: new, at: now });
    s.seen.retain(|_, e| now - e.at < GONE);
    s.glows.retain(|g| now - g.1 < AGAIN);
    let fresh: Vec<_> = changed.iter().filter(|r| !s.glows.iter().any(|g| overlaps(&g.0, r))).map(|r| (r.clone(), now)).collect();
    s.glows.extend(fresh);
    s.glows.sort_by_key(|g| g.0.start);

    if s.watch.as_ref().is_none_or(|w| !Arc::ptr_eq(&w.memory, &m.memory)) {
        s.watch = Some(start(ctx, m.memory.clone()));
    }
    let parts = |e: &Seen| -> Vec<(u64, Vec<u8>)> {
        let cut = |(o, p): &(u64, Region)| {
            let (a, b) = (e.range.start.max(*o), e.range.end.min(o + (p.range.end - p.range.start)));
            (a < b).then(|| (p.range.start + (a - o), e.bytes[(a - e.range.start) as usize..(b - e.range.start) as usize].to_vec()))
        };
        layout.parts().iter().filter_map(cut).collect()
    };
    if let Some(w) = &s.watch {
        *w.shown.lock().unwrap() = s.seen.values().flat_map(parts).collect();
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
