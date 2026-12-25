//! Facts without stopping: calls with what they were given and what came back, and a governor that
//! keeps this from slowing the program down too much. Marks, which fire once, are in `marks`.
use super::{
    engine::{Engine, Next},
    facts::call_before,
    marks::Marks,
    run::{AfterWindow, calls},
};
use crate::dbg::{Place, What};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    time::{Duration, Instant},
};

/// The part of its time that a program may lose to logging, and how much of that at once.
const SHARE: f64 = 0.12;
const AT_ONCE: Duration = Duration::from_millis(100);
/// How often to look for places that have rested long enough.
const LOOK: Duration = Duration::from_millis(20);
/// Rests get shorter again if nothing was owed to the program for so long, and never longer than so many
/// times the usual.
const CALM: Duration = Duration::from_secs(10);
const LONGEST: u32 = 32;
/// What Windows takes to bring an exception to us and to let the program go on, which we cannot see.
const TRANSIT: Duration = Duration::from_micros(15);

#[derive(Default)]
pub struct Taps {
    /// Calls that `Command::Learn` asks about, and functions. `wanted` and `sync` see to their `int3`s.
    /// With each, whether a `call` was there when hexed first looked. If so, it goes in nowhere else.
    pub at: BTreeMap<u64, bool>,
    calls: Vec<Place>,
    /// Calls under way of each thread, on each of its stacks, the innermost last.
    open: HashMap<(u32, u64), Vec<Open>>,
    /// Where they come back to, and how many of them do. An `int3` stays there when none does, because
    /// most places call again; one that is hit for nothing goes.
    back: HashMap<u64, u32>,
    load: Load,
    pub marks: Marks,
    #[cfg(test)]
    pub reached: u64,
}

/// A call whose result is still to come.
struct Open {
    /// The entry that says it was made, and its place.
    seq: u64,
    at: u64,
    /// Where it comes back to, with a stack pointer that is not lower than this.
    next: u64,
    least_sp: u64,
    /// The stack pointer it cannot be under way with any more.
    over: u64,
}

/// What logging costs the program.
struct Load {
    /// Time taken that the program has not made up for yet, and when that was worked out.
    debt: Duration,
    seen: Instant,
    /// Who took it, since somebody was last sent to rest.
    spent: HashMap<u64, Duration>,
    /// Places that are left alone until then.
    resting: BTreeMap<u64, Instant>,
    /// Everything that only writes something down is left alone until then, because even the first visits to
    /// so many places are too much.
    pause: Option<Instant>,
    /// How many times as long as usual places rest, and since when. It grows with every pause, until those
    /// that are reached all the time leave room for the others.
    longer: u32,
    since: Instant,
    /// When somebody last looked for whose rest is over.
    looked: Instant,
    /// It was said that breakpoints are left alone because of a pause.
    told: bool,
    /// Places that something was missed at which nobody has been told of.
    short: HashSet<u64>,
    /// Since when the program has been held for one of them.
    now: Option<(u64, Instant)>,
}

impl Default for Load {
    fn default() -> Self {
        let now = Instant::now();
        Self { debt: Duration::ZERO, seen: now, spent: HashMap::new(), resting: BTreeMap::new(), pause: None, longer: 1, since: now, looked: now, told: false, short: HashSet::new(), now: None }
    }
}

impl Load {
    /// Who has cost the most. Not a place where calls only come back to: they would still be told, but none
    /// of their results.
    fn dearest(&self, logs: impl Fn(&u64) -> bool) -> Option<u64> {
        self.spent.iter().filter(|s| !self.resting.contains_key(s.0) && logs(s.0)).max_by_key(|s| s.1).map(|s| *s.0)
    }
}

impl Taps {
    /// Whether an `int3` belongs there.
    pub fn stand(&self, at: u64) -> bool {
        self.learns(at) || self.back.contains_key(&at) && !self.load.resting.contains_key(&at)
    }
    /// Whether who gets there is asked about the call. Another call may come back to the same place, and
    /// that is still told when this one is left alone.
    pub fn learns(&self, at: u64) -> bool {
        self.at.contains_key(&at) && !self.rests(at)
    }
    pub fn all(&self) -> impl Iterator<Item = u64> {
        self.at.keys().chain(self.back.keys()).copied().filter(|a| self.stand(*a))
    }
    /// Whoever only writes something down there is left alone, because the program could not keep its speed.
    pub fn rests(&self, at: u64) -> bool {
        self.load.pause.is_some() || self.load.resting.contains_key(&at)
    }

    /// Nothing comes back to these places any more, or nobody is to learn of it.
    pub fn give_up(&mut self, gone: impl Fn(u64) -> bool) {
        self.back.retain(|a, _| !gone(*a));
        self.open.values_mut().for_each(|o| o.retain(|o| !gone(o.next)));
        self.open.retain(|_, o| !o.is_empty());
    }

    /// Drop places that no call comes back to. `sync` takes their `int3`s out.
    pub fn tidy(&mut self) {
        self.back.retain(|_, n| *n > 0);
    }

    pub fn clear(&mut self) {
        self.at.clear();
        self.open.clear();
        self.back.clear();
        self.load = Load::default();
    }

    /// The program stops, and how long that takes is up to the user.
    pub fn settle_up(&mut self) {
        self.load.now = None;
    }
}

impl Engine {
    /// Calls to learn about. They are found again whenever modules change.
    pub(super) fn learn_calls(&mut self, calls: Vec<Place>) {
        self.taps.calls = calls;
        self.find_calls();
        self.taps.tidy();
        self.dirty = true;
        self.sync();
    }

    pub(super) fn find_calls(&mut self) {
        let calls = std::mem::take(&mut self.taps.calls);
        let places: Vec<u64> = calls.iter().filter_map(|p| self.resolve(p)).collect();
        let look = |a| self.taps.at.get(&a).copied().unwrap_or_else(|| self.instruction(a).is_some_and(|i| super::run::calls(&i)));
        self.taps.at = places.into_iter().map(|a| (a, look(a))).collect();
        self.taps.calls = calls;
    }

    /// The program has put something else in these places, which are sorted. Nobody has asked for an `int3`
    /// in just those, so there will be none.
    pub(super) fn replaced(&mut self, gone: &[u64]) {
        if gone.is_empty() {
            return;
        }
        let gone = |a: u64| gone.binary_search(&a).is_ok();
        self.taps.give_up(gone);
        self.taps.at.retain(|a, _| !gone(*a));
        let mut calls = std::mem::take(&mut self.taps.calls);
        calls.retain(|p| !self.resolve(p).is_some_and(gone));
        self.taps.calls = calls;
    }

    /// A thread has got to `at`. `None` if nobody but a mark or a breakpoint waits there.
    pub(super) fn tap_reached(&mut self, tid: u32, at: u64) -> Option<Next> {
        self.met(at);
        if !self.taps.stand(at) {
            return None;
        }
        let of = if self.taps.back.contains_key(&at) { self.came_back(tid, at) } else { None };
        self.charge(of.unwrap_or(at));
        if self.taps.learns(at) {
            #[cfg(test)]
            {
                self.taps.reached += 1;
            }
            let short = self.fell_short(at);
            self.log_call(tid, at, short);
        }
        Some(self.windowed(tid, AfterWindow::Tap(at)))
    }

    /// `tid` is about to make a call, or has just got into a function: tell what it was given, and
    /// wait for what comes back. `false` if it is neither.
    pub(super) fn log_call(&mut self, tid: u32, at: u64, short: bool) -> bool {
        let (Some(cpu), Some(i)) = (self.cpu(tid), self.instruction(at)) else { return false };
        let sp = cpu.sp();
        let (what, to, next, least_sp, over) = if calls(&i) {
            let Some(what) = self.call_of(tid, &cpu, &i) else { return false };
            let to = if let What::Call { to, .. } = &what { to.address(&self.known) } else { 0 };
            (what, to, i.next_ip(), self.least_sp(&i, &cpu), sp)
        } else {
            let size = self.pointer();
            let there = |va: u64, out: &mut [u8]| self.shared.remote.peek(va, out);
            let next = self.shared.remote.pointer(sp, size).filter(|n| call_before(&there, *n, size as u32 * 8).is_some_and(|c| self.leads_to(&c, at)));
            let Some(next) = next.filter(|_| self.function_at(at).is_none_or(|start| start == at)) else { return false };
            let over = sp + size as u64;
            (self.entered(&cpu, at), at, next, over, over)
        };
        // What was called deeper on this stack and is still thought to be under way was left without
        // coming back.
        let key = (tid, self.stack_of(tid, sp));
        // A function that jumps into another one shares its place on the stack with that, but it neither
        // comes back to somewhere else nor gets into itself that way.
        let left = |o: &Open| o.over <= sp || o.over == over && (o.next != next || o.at == at);
        let gone: Vec<u64> = self.taps.open.get_mut(&key).map_or(vec![], |open| {
            let from = open.iter().position(left).unwrap_or(open.len());
            open.drain(from..).map(|o| o.next).collect()
        });
        self.expect_less(gone);
        let seq = self.tell_as(tid, at, what, false, short);
        // Where others are waited for already it is no question whether they come back.
        let new = !self.taps.back.contains_key(&next);
        if !self.taps.load.resting.contains_key(&next) && (!new || self.comes_back(to, next)) {
            self.taps.open.entry(key).or_default().push(Open { seq, at, next, least_sp, over });
            *self.taps.back.entry(next).or_default() += 1;
            if new {
                self.settle(next);
            }
        }
        true
    }

    /// `tid` is where some call comes back to. Returns the place of the call if it is its own.
    fn came_back(&mut self, tid: u32, at: u64) -> Option<u64> {
        let cpu = self.cpu(tid)?;
        let sp = cpu.sp();
        let key = (tid, self.stack_of(tid, sp));
        let open = self.taps.open.entry(key).or_default();
        let from = open.iter().rposition(|o| o.over > sp && (o.next, sp >= o.least_sp) != (at, true)).map_or(0, |i| i + 1);
        let done = open.split_off(from);
        if open.is_empty() {
            self.taps.open.remove(&key);
        }
        // Those from deeper down were left without coming back.
        let outermost = done.iter().filter(|o| o.next == at && sp >= o.least_sp).map(|o| o.over).max();
        let mut of = None;
        for o in done.iter().rev().filter(|o| o.next == at && Some(o.over) == outermost) {
            let what = self.result_of(tid, &cpu, o.seq);
            self.tell(tid, o.at, what);
            of = Some(o.at);
        }
        if done.is_empty() && self.taps.back.get(&at) == Some(&0) {
            self.taps.back.remove(&at);
            self.settle(at);
        }
        self.expect_less(done.iter().map(|o| o.next));
        of
    }

    fn expect_less(&mut self, gone: impl IntoIterator<Item = u64>) {
        for next in gone {
            if let Some(n) = self.taps.back.get_mut(&next) {
                *n = n.saturating_sub(1);
            }
        }
    }

    /// The thread is gone, and so are its calls.
    pub(super) fn forget_calls(&mut self, tid: u32) {
        let gone: Vec<u64> = self.taps.open.extract_if(|k, _| k.0 == tid).flat_map(|(_, open)| open).map(|o| o.next).collect();
        self.expect_less(gone);
    }

    /// Which stack an address is on. Fibers have one each, and what is under way on the one says
    /// nothing about the other.
    pub(super) fn stack_of(&mut self, tid: u32, sp: u64) -> u64 {
        let Some(i) = self.threads.iter().position(|t| t.id == tid) else { return 0 };
        self.place_thread(i);
        let known = self.threads[i].stacks.iter().find(|s| s.contains(&sp)).map(|s| s.start);
        known.or_else(|| self.shared.remote.query(sp).map(|m| m.AllocationBase as u64)).unwrap_or(0)
    }

    // ---- the governor

    /// The program is held for this place since the event came, and `govern` decides whether that is too
    /// much. Where every hit counts nothing can be left out, so it costs what it costs.
    pub(super) fn charge(&mut self, at: u64) {
        if !self.points.iter().any(|p| p.address == Some(at) && p.waits() && !p.quiet()) {
            self.taps.load.now = Some((at, self.event_came));
        }
    }

    /// Work out what the event under way costs the program for the sake of logging, and leave places alone
    /// for a while when that is too much: the one that cost the most, or if that is not enough, all.
    pub(super) fn govern(&mut self) {
        let Some((at, since)) = self.taps.load.now.take() else { return };
        // Where a call came back to that was not told, nobody waits any more. If that place were sent to rest,
        // the results of the next calls that are told would be missing.
        let there = self.taps.stand(at) || self.points.iter().any(|p| p.quiet() && p.address == Some(at));
        let load = &mut self.taps.load;
        load.debt = load.debt.saturating_sub(load.seen.elapsed().mul_f64(SHARE));
        load.seen = Instant::now();
        if load.debt.is_zero() && load.longer > 1 && load.since.elapsed() > CALM {
            (load.longer, load.since) = (load.longer / 2, load.seen);
        }
        let cost = since.elapsed() + TRANSIT;
        load.debt += cost;
        if there {
            *load.spent.entry(at).or_default() += cost;
        }
        let (much, most) = (load.debt > AT_ONCE.mul_f64(0.75), load.debt > AT_ONCE);
        if load.pause.is_none() && much {
            self.rest();
        }
        let others = self.taps.at.len() + self.points.iter().filter(|p| p.quiet()).count() > self.taps.load.resting.len();
        if most && others {
            self.pause_logs();
        }
    }

    /// Send the place to rest that has cost the most.
    fn rest(&mut self) {
        let begun = Instant::now();
        let load = &mut self.taps.load;
        let logs = |at: &u64| self.taps.at.contains_key(at) || self.points.iter().any(|p| p.quiet() && p.address == Some(*at));
        let Some(most) = load.dearest(logs) else { return };
        load.spent.clear();
        load.resting.insert(most, begun + AT_ONCE.div_f64(2.0 * SHARE) * load.longer);
        // If it is where calls come back to, their results are lost.
        self.taps.give_up(|a| a == most);
        self.settle(most);
        self.renew_slots();
        let place = self.locate(most);
        if let Some(p) = self.points.iter_mut().find(|p| p.quiet() && p.address == Some(most) && !p.spared) {
            p.spared = true;
            let how = if p.executes() { "reached" } else { "used" };
            // At the place, so that the line leads there and says its name.
            self.tell(self.view.thread, most, What::Remark(format!("{place} is {how} too often to log every time")));
        }
        self.taps.load.debt += begun.elapsed();
    }

    /// Leave everything alone that only writes something down, until half of what may be owed is made up
    /// for. Calls under way still tell their results.
    fn pause_logs(&mut self) {
        let begun = Instant::now();
        let load = &mut self.taps.load;
        if load.pause.replace(begun).is_none() {
            (load.longer, load.since) = ((load.longer * 2).min(LONGEST), begun);
            self.taps.tidy();
            self.dirty = true;
            self.sync();
            self.renew_slots();
            if self.points.iter().any(|p| p.quiet()) && !std::mem::replace(&mut self.taps.load.told, true) {
                self.remark("Too much is logged at once, so some of it is left out".into());
            }
        }
        let load = &mut self.taps.load;
        load.debt += begun.elapsed();
        load.pause = Some(Instant::now() + load.debt.saturating_sub(AT_ONCE / 2).div_f64(SHARE));
    }

    /// Go back to places that have rested long enough.
    pub(super) fn end_rests(&mut self) {
        let now = Instant::now();
        let load = &mut self.taps.load;
        if now < load.looked + LOOK {
            return;
        }
        load.looked = now;
        let over = load.pause.take_if(|until| *until <= now).is_some();
        let mut back: Vec<u64> = load.resting.extract_if(.., |_, until| *until <= now).map(|r| r.0).collect();
        if back.is_empty() && !over {
            return;
        }
        load.short.extend(&back);
        if over {
            load.short.extend(self.taps.at.keys().copied().chain(self.points.iter().filter(|p| p.quiet()).filter_map(|p| p.address)));
            self.dirty = true;
            self.sync();
        } else {
            back.retain(|at| self.wanted(*at));
            self.put(&back);
            // Whatever could not go in with the others.
            back.into_iter().for_each(|at| self.settle(at));
        }
        self.renew_slots();
        self.taps.load.debt += now.elapsed();
    }

    /// Debug registers rest and come back like everything else.
    fn renew_slots(&mut self) {
        if self.assign_slots() {
            // What was written meanwhile went by unseen.
            self.learn_watched();
            self.hand_out_slots();
        }
    }

    /// Whether something was missed at a place since the last entry about it.
    pub(super) fn fell_short(&mut self, at: u64) -> bool {
        self.taps.load.short.remove(&at)
    }

    /// Where a place is now. `None` while its module is not there.
    pub(super) fn resolve(&mut self, p: &Place) -> Option<u64> {
        match p {
            Place::Address(a) => Some(*a),
            Place::Module(name, rva) => self.view.modules.iter().find(|m| m.name.eq_ignore_ascii_case(name)).map(|m| m.base + rva),
            Place::Export(module, name) => self.export(module, name).ok().flatten(),
            Place::Path(_) | Place::Anywhere => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_calls_come_back_to_does_not_rest() {
        let cost = |us| Duration::from_micros(us);
        let load = Load { spent: [(1, cost(5)), (2, cost(9)), (3, cost(7)), (4, cost(3))].into(), resting: [(3, Instant::now())].into(), ..Default::default() };
        assert_eq!(load.dearest(|at| *at != 2), Some(1));
        assert_eq!(load.dearest(|at| *at == 2 || *at == 3), Some(2), "a call that is logged as well may");
    }
}
