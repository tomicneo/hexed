//! Standing still: deciding which thread to show, and collecting everything about the program.
use super::{
    cpu::{Cpu, Part, RESUME},
    engine::{Engine, Thread, is_run, wait},
    exception::{BREAKPOINT, BREAKPOINT_32},
    points,
    record::registers,
    regions,
    run::{Goal, Kind},
};
use crate::dbg::{Memory, Past, Reason, RegionKind, Status};
use std::{rc::Rc, time::{Duration, Instant}};
use windows_sys::Win32::{
    Foundation::{DBG_CONTINUE, LocalFree},
    System::{Diagnostics::Debug::EXCEPTION_DEBUG_EVENT, Threading::GetThreadDescription, WindowsProgramming::QueryThreadCycleTime},
};

impl Engine {
    /// The program stands still; look at it and tell everybody.
    pub fn halt(&mut self, reason: Reason, tid: u32) {
        self.record_stop(&reason, tid);
        self.taps.settle_up();
        self.threads.iter_mut().for_each(|t| t.waits = None);
        if matches!(reason, Reason::Pause | Reason::Ready) {
            self.who_waits();
        }
        let quick = !std::mem::take(&mut self.ran_free);
        self.still = true;
        self.shared.remote.set_still(true);
        self.goal = Goal::Run;
        self.within = None;
        self.unplant(|t| matches!(t.kind, Kind::Goal | Kind::Window));
        self.forget_step();
        self.announce = None;
        self.pausing = false;
        self.deadline = None;
        if reason != Reason::Step {
            // Do not run on through a breakpoint because of keys pressed before it.
            self.deferred.retain(|c| !is_run(c));
        }
        let trapped: Vec<u32> = self.threads.iter().filter(|t| t.trap).map(|t| t.id).collect();
        for id in trapped {
            self.clear_trap(id);
        }
        if !quick {
            self.mend();
        }
        for t in &mut self.threads {
            t.awaited = None;
        }
        if self.threads.iter().any(|t| t.id == tid && !t.helper) {
            self.view.thread = tid;
        } else if !self.threads.iter().any(|t| t.id == self.view.thread && !t.helper) {
            self.view.thread = self.main;
        }
        self.hunt_over();
        self.follow_paths();
        self.sync();
        self.view.stop += 1;
        self.look(quick);
        // An exception that came before hexed did may be on its way to its handler. The processor sets the
        // resume flag at each fault.
        let (new, places) = (self.launched.is_none() && self.view.stop == 1, [self.thread_start, self.dispatcher]);
        for t in self.threads.iter_mut().filter(|t| Some(t.id) != self.pending) {
            let of_it = |c: &&Rc<Cpu>| new && c.flags() & RESUME != 0 || c.dispatched(&self.shared.remote) && !places.contains(&Some(c.ip()));
            t.threw = t.live.as_ref().filter(of_it).map(|c| c.ip()).or(t.threw);
        }
        // The thread whose doing this is has met what is where it stands.
        let done = !matches!(reason, Reason::Pause | Reason::Ready);
        for i in 0..self.threads.len() {
            let t = &self.threads[i];
            // With the resume flag it was just about to go on from there, unless there is an `int3` it was put back to.
            let on = |c: &Cpu| c.flags() & RESUME != 0 && t.fired != Some(c.ip());
            let ip = t.live.as_ref().filter(|c| !on(c) && !(done && t.id == tid)).map(|c| c.ip());
            let new = ip.filter(|ip| ![t.passed, t.owed].contains(&Some(*ip)));
            let fired = t.fired.is_some();
            self.threads[i].unmet = new.filter(|ip| self.wanted(*ip) || !fired && self.slots.iter().flatten().any(|s| s.executes() && s.address == *ip));
            self.threads[i].fired = None;
        }
        let past = self.past(reason.clone());
        if let Some(t) = self.thread(past.thread) {
            t.kept = t.shown.clone().map(|cpu| (cpu, past.stack.0, past.stack.1.clone()));
        }
        self.keep_stop(past);
        self.view.status = Status::Stopped(reason);
        self.publish();
    }

    /// This stop, slim enough to keep hundreds of them.
    fn past(&self, reason: Reason) -> Past {
        let v = &self.view;
        let sp = v.sp().unwrap_or(0);
        let mut stack = vec![0; Past::STACK];
        let n = self.shared.remote.read(sp, &mut stack);
        stack.truncate(n);
        Past {
            stop: v.stop,
            thread: v.thread,
            reason,
            registers: v.registers.clone(),
            frames: v.frames.iter().take(Past::FRAMES).cloned().collect(),
            stack: (sp, stack.into()),
            modules: v.modules.clone(),
            regions: v.regions.clone(),
        }
    }

    /// Collect threads, regions, registers and frames. `quick` if only one thread did one thing.
    pub fn look(&mut self, quick: bool) {
        for i in 0..self.threads.len() {
            self.cpu(self.threads[i].id);
            if !quick {
                self.place_thread(i);
            }
            let given = points::registers(&self.slots);
            let t = &mut self.threads[i];
            // Programs can restore an old state of their registers.
            if t.live.as_ref().is_some_and(|c| !points::same(&c.debug(), &given)) {
                t.slots = u64::MAX;
            }
            t.before = std::mem::replace(&mut t.shown, t.live.clone());
            if !quick {
                t.suspended = Self::suspend_count(t) > 0;
                let mut text = std::ptr::null_mut();
                unsafe {
                    if GetThreadDescription(t.handle, &mut text) >= 0 && !text.is_null() {
                        let n = (0..).take_while(|&i| *text.add(i) != 0).count();
                        if n > 0 {
                            t.name = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
                        }
                        LocalFree(text as _);
                    }
                }
            }
        }
        self.show_threads();
        let mut stacks: Vec<_> = self.threads.iter().flat_map(|t| t.stacks.iter().filter(|s| !s.is_empty()).cloned()).collect();
        stacks.sort_by_key(|s| s.start);
        // One instruction cannot change the map, except by growing its stack.
        let same = quick && self.selected_cpu().is_some_and(|c| self.region_is_known(c.sp()));
        if !same {
            let now = self.regions.walk(&self.shared.remote, &stacks);
            // Stops that are kept for looking back share one map as long as it stays the same.
            if now[..] != self.view.regions[..] {
                self.view.regions = now.into();
            }
        }
        self.look_at_selected();
    }

    /// The memory at `va` is as it was the last time.
    pub fn region_is_known(&self, va: u64) -> bool {
        let Some(m) = self.shared.remote.query(va) else { return false };
        let now = regions::region(&m, RegionKind::Private);
        let i = self.view.regions.partition_point(|r| r.range.end <= va);
        self.view.regions.get(i).is_some_and(|r| r.range.contains(&va) && (r.range.end, r.write, r.guard) == (now.range.end, now.write, now.guard))
    }

    pub fn selected_cpu(&mut self) -> Option<Rc<Cpu>> {
        self.cpu(self.view.thread)
    }

    /// Registers and call stack of the selected thread.
    pub fn look_at_selected(&mut self) {
        self.show_threads();
        let Some(cpu) = self.selected_cpu() else {
            self.view.registers.clear();
            self.view.frames.clear();
            return;
        };
        let id = self.view.thread;
        let before = self.thread(id).and_then(|t| t.before.clone());
        self.view.registers = cpu.list(before.as_deref());
        self.view.frames = self.unwinder.walk(&self.shared.remote, &self.view.modules, &cpu);
    }

    /// Stop without a debug event: hold every thread. Works even when the program is stuck in a
    /// way that a thread made for breaking in could not get out of.
    pub fn pause(&mut self) {
        let first = self.deadline.take().is_some();
        let busy = self.busy_thread();
        self.freeze_all();
        let busy = busy.or_else(|| self.ready_thread());
        // Something may have happened just before; then that is the reason to stop.
        if !self.gather() || !self.step_back() || self.threads.is_empty() {
            return;
        }
        self.ran_free = true;
        let reason = if first || (self.view.stop == 0 && self.launched.is_none()) { Reason::Ready } else { Reason::Pause };
        self.halt(reason, busy.unwrap_or(self.view.thread));
    }

    /// Hold everybody and hear what has happened until then. Whoever has met something stays there, because no
    /// window opens before the program goes on. `false` if one of these events has stopped or ended it.
    pub(super) fn gather(&mut self) -> bool {
        let pausing = std::mem::replace(&mut self.pausing, true);
        self.freeze_all();
        while let Some(e) = wait(0) {
            self.event(&e);
            if self.still || self.over {
                return false;
            }
        }
        self.pausing = pausing;
        true
    }

    /// The `int3` of ours that a thread has run into without us having heard of it. It is seen right behind
    /// that. So is one that has run the single byte there, but that is not in an exception, or in one that
    /// was told.
    pub(super) fn behind(&mut self, id: u32) -> Option<u64> {
        let cpu = self.cpu(id).filter(|c| self.pending != Some(id) && c.throwing() && !c.between())?;
        let (ip, at) = (cpu.ip(), cpu.ip().wrapping_sub(1));
        let known = self.throws_at(id, ip) || self.thread(id).is_some_and(|t| t.told == registers(&cpu) || [t.passed, t.owed].contains(&Some(ip)));
        (!known && (self.shared.remote.patched(at) || self.shared.remote.marked(at))).then_some(at)
    }

    /// Everybody is held. Put those back who have run into an `int3` that they have yet to tell of. They do
    /// so again when the program goes on. `false` if something else has stopped or ended it meanwhile.
    fn step_back(&mut self) -> bool {
        for id in self.threads.iter().filter(|t| !t.held && !t.helper && Self::suspend_count(t) == 0).map(|t| t.id).collect::<Vec<_>>() {
            let Some(at) = self.behind(id) else { continue };
            let go_to = |e: &mut Self, ip, resume| {
                e.edit(id, |c| {
                    c.set_ip(ip);
                    c.set_flags(c.flags() & !RESUME | resume);
                    Some(Part::Control)
                })
            };
            // Should it have been there in another way after all, it runs into it now and stands behind it as it
            // did. A debug register at the same place must not come first, now or later: it did before.
            let resume = if self.slots.iter().flatten().any(|s| s.executes() && s.address == at) { RESUME } else { 0 };
            go_to(self, at, RESUME);
            self.thaw(id);
            let begun = Instant::now();
            loop {
                if let Some(e) = wait(1) {
                    // Windows may work out the place only now, as one byte before where the thread has been put.
                    let there = e.dwDebugEventCode == EXCEPTION_DEBUG_EVENT && {
                        let r = unsafe { &e.u.Exception.ExceptionRecord };
                        matches!(r.ExceptionCode as u32, BREAKPOINT | BREAKPOINT_32) && [at, at - 1].contains(&(r.ExceptionAddress as u64))
                    };
                    if !(there && e.dwThreadId == id) {
                        self.event(&e);
                        if self.still || self.over {
                            return false;
                        }
                        continue;
                    }
                    self.pending = Some(id);
                    self.freeze(id);
                    self.edit(id, |c| {
                        c.set_flags(c.flags() & !RESUME | resume);
                        Some(Part::Control)
                    });
                    if let Some(t) = self.thread(id) {
                        t.fired = (resume != 0).then_some(at);
                    }
                    self.answer(DBG_CONTINUE);
                    break;
                }
                // On a crowded computer it can take long until it gets to run.
                self.freeze(id);
                if begun.elapsed() > Duration::from_millis(500) && self.cpu(id).is_none_or(|c| c.ip() == at) {
                    go_to(self, at + 1, 0);
                    break;
                }
                self.thaw(id);
            }
        }
        true
    }

    /// The thread that uses the processor right now, or else the one looked at last.
    pub fn busy_thread(&self) -> Option<u32> {
        let before: Vec<u64> = self.threads.iter().map(cycles).collect();
        let mut busy = vec![];
        // On a crowded computer even a busy thread has to wait for its turn.
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(5));
            let used = self.threads.iter().zip(&before).map(|(t, b)| (cycles(t).saturating_sub(*b), t.id));
            busy = used.filter(|u| u.0 > 1_000_000).collect();
            if !busy.is_empty() {
                break;
            }
        }
        if busy.iter().any(|u| u.1 == self.view.thread) {
            return Some(self.view.thread);
        }
        busy.into_iter().max().map(|u| u.1)
    }

    /// The one that would use the processor if the computer was less busy: of those that do not wait
    /// inside Windows, which all are held by now, the one that has used it the most.
    fn ready_thread(&mut self) -> Option<u32> {
        let all: Vec<u32> = self.threads.iter().filter(|t| !t.helper && !t.held && Self::suspend_count(t) == 0).map(|t| t.id).collect();
        let mut ready = vec![];
        for id in all {
            let Some(cpu) = self.cpu(id) else { continue };
            // Right behind the call into the kernel, or not even begun.
            let called = matches!(self.shared.remote.array(cpu.native_ip().wrapping_sub(2)), Some([0x0F, 0x05] | [0xCD, 0x2E]));
            if !called && self.thread_start != Some(cpu.ip()) {
                ready.push(id);
            }
        }
        self.threads.iter().filter(|t| ready.contains(&t.id)).max_by_key(|t| cycles(t)).map(|t| t.id)
    }
}

/// How much of the processor a thread has used in its life.
fn cycles(t: &Thread) -> u64 {
    let mut n = 0;
    unsafe { QueryThreadCycleTime(t.handle, &mut n) };
    n
}
