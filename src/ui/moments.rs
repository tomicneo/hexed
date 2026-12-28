//! What just happened, for the themes to show. Nothing in the app reports it: a few things are compared
//! with how they were a frame ago. Only saving has to be told, since undoing everything looks the same.
use super::{App, anim, theme};
use crate::dbg::{Reason, Status};
use eframe::egui::{Context, Id};
use std::sync::{Arc, Mutex};

/// Something that happened. The share is how much of it is done.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Moment {
    Open(f32),
    Edit,
    Save,
    Fail,
    Jump,
    Search(f32),
    Run,
    Stop,
    Step,
    Break,
    Crash,
    Exit,
    Learn,
}

impl Moment {
    /// One of each, in the order of the numbers the shaders get, which begin at 1.
    pub const ALL: [Moment; 13] = [Self::Open(1.0), Self::Edit, Self::Save, Self::Fail, Self::Jump, Self::Search(1.0), Self::Run, Self::Stop, Self::Step, Self::Break, Self::Crash, Self::Exit, Self::Learn];

    pub fn number(self) -> usize {
        Self::ALL.iter().position(|m| std::mem::discriminant(m) == std::mem::discriminant(&self)).unwrap() + 1
    }
    pub fn progress(self) -> f32 {
        if let Moment::Open(p) | Moment::Search(p) = self { p } else { 1.0 }
    }
}

/// What the program that is being debugged does.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    #[default]
    None,
    Stopped,
    Running,
    Ended,
    Crashed,
}

#[derive(Clone, Copy)]
pub struct Happened {
    pub what: Moment,
    pub began: f64,
    /// Last time it happened. Something that is repeated goes on instead of starting over, so that
    /// nothing flashes however long a key is held.
    pub last: f64,
    /// Tells it from others of its kind.
    pub number: u64,
}

/// Seconds until everything is over.
pub const LASTS: f64 = 1.2;
/// Within this long it is the same thing again, which keeps everything below three times a second.
const AGAIN: f64 = 0.34;
/// More than anyone can follow.
pub const MOST: usize = 16;

/// How things were a frame ago.
#[derive(Clone, PartialEq, Default)]
struct Snapshot {
    doc: Option<u64>,
    revision: u64,
    read: bool,
    jumped: Option<f64>,
    searching: Option<f32>,
    ran: usize,
    status: Status,
    stop: u64,
}

#[derive(Default)]
struct Memory {
    before: Snapshot,
    list: Vec<Happened>,
    state: State,
    since: f64,
    count: u64,
    /// Nothing is shown of what the program does that is being debugged.
    calm: bool,
}

fn memory(ctx: &Context) -> Arc<Mutex<Memory>> {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Arc<Mutex<Memory>>>(Id::unique("moments")).clone())
}

impl Memory {
    fn add(&mut self, what: Moment, now: f64) {
        self.list.retain(|h| now - h.last < LASTS);
        if let Some(h) = self.list.iter_mut().find(|h| h.what.number() == what.number() && now - h.last < AGAIN) {
            (h.last, h.what) = (now, what);
            return;
        }
        if self.list.len() == MOST {
            self.list.remove(0);
        }
        self.count += 1;
        self.list.push(Happened { what, began: now, last: now, number: self.count });
    }
}

/// Says that something happened. With reduced motion nothing does.
pub fn tell(ctx: &Context, what: Moment) {
    if !anim::reduced() {
        memory(ctx).lock().unwrap().add(what, ctx.input(|i| i.time));
        ctx.request_repaint();
    }
}

/// What has not died away yet, oldest first.
pub fn alive(ctx: &Context) -> Vec<Happened> {
    let now = ctx.input(|i| i.time);
    let m = memory(ctx);
    let m = m.lock().unwrap();
    if anim::reduced() { vec![] } else { m.list.iter().filter(|h| now - h.last < LASTS).copied().collect() }
}

/// From 1 to 0 for as long as the running theme shows this in the views, and 0 otherwise.
pub fn shown(ctx: &Context, what: Moment) -> f32 {
    let lasts = (theme::world().spec().shows)(what);
    let Some(h) = alive(ctx).into_iter().rev().find(|h| h.what.number() == what.number()) else { return 0.0 };
    let t = 1.0 - (ctx.input(|i| i.time) - h.began) as f32 / lasts.max(1e-3);
    if t > 0.0 {
        ctx.request_repaint();
    }
    t.max(0.0)
}

/// What the program does, and since when, for the themes. Without animations while debugging they are told of none.
pub fn state(ctx: &Context) -> (State, f64) {
    let m = memory(ctx);
    let m = m.lock().unwrap();
    if m.calm { (State::None, -1e3) } else { (m.state, m.since) }
}

fn state_of(s: &Status) -> State {
    match s {
        Status::Starting | Status::Running => State::Running,
        Status::Stopped(Reason::Exception { .. }) => State::Crashed,
        Status::Stopped(_) => State::Stopped,
        Status::Exited(_) => State::Ended,
        Status::Detached | Status::Failed(_) => State::None,
    }
}

/// Once a frame, when all of it is drawn.
pub fn look(app: &App, ctx: &Context) {
    // What is only looked at has no moments of its own: nothing in the window moves because it runs.
    let view = app.debug.view();
    let doc = app.docs.get(app.active);
    let (status, stop) = view.as_ref().filter(|v| app.debug.active() && !v.looks).map_or((None, 0), |v| (Some(v.status.clone()), v.stop));
    let after = Snapshot {
        doc: doc.map(|d| d.id),
        // Memory of a program is read anew at every stop, which is not an edit.
        revision: doc.filter(|d| d.live.is_none()).map_or(0, |d| d.buffer.generation),
        read: doc.is_some_and(|d| !d.overview.buckets.is_empty()),
        jumped: doc.and_then(|d| d.view.pulse.as_ref()).map(|p| p.1),
        // What is worked out by itself in the background is no search.
        searching: doc.and_then(|d| d.search.job.as_ref().map(|j| &j.token).or(d.search.refs_job.as_ref().map(|j| &j.1.token)).or(d.narrow.job.as_ref().map(|j| &j.token))).and_then(|t| t.progress()),
        ran: doc.map_or(0, |d| d.rows.ran.1.len()),
        status: status.clone().unwrap_or(Status::Detached),
        stop,
    };
    let now = ctx.input(|i| i.time);
    let m = memory(ctx);
    let mut m = m.lock().unwrap();
    m.calm = !app.settings.debug_motion;
    if m.before == after {
        return;
    }
    let before = std::mem::replace(&mut m.before, after.clone());
    let mut new = vec![];
    // Its memory opens because it was started, and is read, moved to and learned from because it stopped.
    let turned = (&after.status, after.stop) != (&before.status, before.stop);
    let calm = m.calm && (turned || doc.is_some_and(|d| d.live.is_some()));
    if after.doc.is_some() && after.doc != before.doc {
        new.push(Moment::Open(after.read as u8 as f32));
    } else if after.doc.is_some() {
        if after.read && !before.read {
            new.push(Moment::Open(1.0));
        }
        if after.revision != before.revision {
            new.push(Moment::Edit);
        }
        if after.jumped != before.jumped && after.jumped.is_some() {
            new.push(Moment::Jump);
        }
        if after.ran > before.ran {
            new.push(Moment::Learn);
        }
        if let Some(p) = after.searching {
            new.push(Moment::Search(p));
        }
    }
    if calm {
        // Where somebody goes, and what they look for, is theirs.
        new.retain(|w| !turned && matches!(w, Moment::Jump | Moment::Search(_) | Moment::Edit));
    }
    if turned {
        let state = state_of(&after.status);
        if state != m.state {
            (m.state, m.since) = (state, now);
        }
        let shown = match &after.status {
            Status::Starting => None,
            Status::Running => Some(Moment::Run),
            Status::Stopped(Reason::Step) => Some(Moment::Step),
            Status::Stopped(Reason::Breakpoint(_) | Reason::Trap | Reason::NewCode | Reason::Until) => Some(Moment::Break),
            Status::Stopped(Reason::Exception { .. }) => Some(Moment::Crash),
            Status::Stopped(_) => Some(Moment::Stop),
            Status::Exited(_) => Some(Moment::Exit),
            Status::Detached => None,
            Status::Failed(_) => Some(Moment::Fail),
        };
        new.extend(shown.filter(|_| !m.calm));
    }
    if anim::reduced() || new.is_empty() {
        return;
    }
    new.into_iter().for_each(|what| m.add(what, now));
    ctx.request_repaint();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_repeated_goes_on_instead_of_starting_over() {
        let mut m = Memory::default();
        // A key held for three seconds.
        for i in 0..90 {
            m.add(Moment::Step, i as f64 / 30.0);
        }
        assert_eq!((m.list.len(), m.count, m.list[0].began), (1, 1, 0.0));
        m.add(Moment::Step, 3.5);
        assert_eq!(m.count, 2);
        for i in 0..100 {
            m.add(Moment::ALL[i % 13], 4.0 + i as f64);
        }
        assert!(m.list.len() <= MOST);
    }

    #[test]
    fn every_moment_has_a_number_of_its_own() {
        let mut all: Vec<_> = Moment::ALL.iter().map(|m| m.number()).collect();
        all.dedup();
        assert_eq!(all, (1..=13).collect::<Vec<_>>());
    }
}
