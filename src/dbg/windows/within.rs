//! A step that is over when the thread leaves some ranges of code, which are a line of source.
//!
//! A loop on one line can go round a million times. Where the ranges allow it, breakpoints of our own
//! wait at every way out and the thread runs freely; otherwise it goes on instruction by instruction.
use super::{
    engine::{Engine, GO, Next},
    run::{Arrival, Goal, Kind, Temp, calls, repeats},
};
use crate::{
    dbg::{Enter, Memory},
    re::image::Arch,
};
use iced_x86::{Decoder, DecoderOptions, FlowControl, Instruction, OpKind, Register};
use std::ops::Range;

/// So much code belongs to a line at most, and so many ways lead out of it.
const CODE: u64 = 0x4000;
const EXITS: usize = 64;

pub struct Within {
    thread: u32,
    ranges: Vec<Range<u64>>,
    into: Option<Enter>,
    /// The instruction under way is a call to look into: where it comes back to, the stack pointer
    /// before it, and the least one after it.
    called: Option<(u64, u64, u64)>,
    /// It returns from the function, so the step is over wherever that leads.
    returns: bool,
    /// In a called function, where its first line begins.
    first: Option<u64>,
}

impl Within {
    pub(super) fn covers(&self, at: u64) -> bool {
        self.ranges.iter().any(|r| r.contains(&at))
    }
}

impl Engine {
    pub(super) fn step_within(&mut self, ranges: Vec<Range<u64>>, into: Option<Enter>) {
        let thread = self.view.thread;
        self.within = Some(Within { thread, ranges, into, called: None, returns: false, first: None });
        match self.within_goal(thread) {
            Some(goal) => self.go(goal, false),
            None => self.within = None,
        }
    }

    /// `tid` has got to where it was to stop. `None` if that is the end, or if somebody else wants it to stop.
    pub(super) fn within_step(&mut self, tid: u32, why: Arrival) -> Option<Next> {
        if self.within.as_ref()?.thread != tid || matches!(why, Arrival::Point(_) | Arrival::Watch(_)) {
            return None;
        }
        let (ip, sp) = self.cpu(tid).map(|c| (c.ip(), c.sp()))?;
        self.unplant(|t| (t.kind, t.thread) == (Kind::Goal, Some(tid)));
        let w = self.within.as_mut()?;
        let (called, returned, first) = (w.called.take(), std::mem::take(&mut w.returns), w.first.take());
        if let Some((back, _, least_sp)) = called.filter(|c| sp < c.1) {
            let first = w.into.as_ref().and_then(|into| (into.0)(ip));
            if first == Some(ip) {
                return None;
            }
            w.first = first;
            let mut wait = |at, least_sp| self.plant(Temp { at, thread: Some(tid), least_sp, kind: Kind::Goal }).is_ok();
            // It may return without ever getting to its first line.
            let good = [first.is_some_and(|at| wait(at, 0)), wait(back, least_sp)];
            if !good.contains(&true) {
                return None;
            }
            self.goal = Goal::Until { thread: Some(tid), step: true };
            return Some(GO);
        }
        if returned || first == Some(ip) || !w.covers(ip) {
            return None;
        }
        self.goal = self.within_goal(tid)?;
        Some(GO)
    }

    /// The next piece of the way.
    fn within_goal(&mut self, tid: u32) -> Option<Goal> {
        let cpu = self.cpu(tid)?;
        let (ip, sp) = (cpu.ip(), cpu.sp());
        let one = Goal::Into { thread: tid, begun: false, from: Some(ip) };
        let until = Goal::Until { thread: Some(tid), step: true };
        let Some(i) = self.instruction(ip) else { return Some(one) };
        let exits = self.exits(ip, sp, i);
        let call = calls(&i) && self.comes_back(i.near_branch_target(), i.next_ip());
        let least_sp = self.least_sp(&i, &cpu);
        let w = self.within.as_mut()?;
        if let Some((exits, least_sp)) = exits {
            let planted = exits.iter().all(|at| self.plant(Temp { at: *at, thread: Some(tid), least_sp, kind: Kind::Goal }).is_ok());
            if planted {
                return Some(until);
            }
            self.unplant(|t| (t.kind, t.thread) == (Kind::Goal, Some(tid)));
            return Some(one);
        }
        if call && w.into.is_some() {
            w.called = Some((i.next_ip(), sp, least_sp));
            return Some(one);
        }
        w.returns = i.flow_control() == FlowControl::Return;
        if (call || repeats(&i)) && self.plant(Temp { at: i.next_ip(), thread: Some(tid), least_sp, kind: Kind::Goal }).is_ok() {
            return Some(until);
        }
        Some(one)
    }

    /// Where the thread can get to from the ranges, if it can be left to run until then, and with which
    /// stack pointer at least. Instructions that lead who knows where count as a way out, just before
    /// they run.
    fn exits(&self, ip: u64, sp: u64, now: Instruction) -> Option<(Vec<u64>, u64)> {
        let w = self.within.as_ref()?;
        let inside = |at: u64| w.covers(at);
        if !inside(ip) || w.ranges.iter().map(|r| r.end.saturating_sub(r.start)).try_fold(0, u64::checked_add)? > CODE {
            return None;
        }
        let blind = |i: &Instruction| matches!(i.flow_control(), FlowControl::Return | FlowControl::IndirectBranch);
        if blind(&now) {
            return None;
        }
        let mut out: Vec<u64> = vec![];
        let mut calling = false;
        let mut moves_stack = false;
        for r in &w.ranges {
            let mut code = vec![0; (r.end - r.start) as usize];
            if self.shared.remote.read(r.start, &mut code) < code.len() {
                return None;
            }
            for i in Decoder::with_ip(self.pointer() as u32 * 8, &code, r.start, DecoderOptions::NONE).iter() {
                if i.is_invalid() {
                    return None;
                }
                match i.flow_control() {
                    FlowControl::Next | FlowControl::Interrupt | FlowControl::Exception => {}
                    FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch if near(&i) => out.push(i.near_branch_target()),
                    FlowControl::Return | FlowControl::IndirectBranch => out.push(i.ip()),
                    FlowControl::Call | FlowControl::IndirectCall if calls(&i) => calling = true,
                    _ => return None,
                }
                moves_stack |= !calls(&i) && i.flow_control() != FlowControl::Return && (i.is_stack_instruction() || i.op_count() > 0 && i.op0_kind() == OpKind::Register && i.op0_register().full_register() == Register::RSP);
                if !matches!(i.flow_control(), FlowControl::UnconditionalBranch | FlowControl::Return | FlowControl::IndirectBranch) {
                    out.push(i.next_ip());
                }
            }
        }
        // Then the function can come by here again, deeper. That shows in the stack pointer, if it stays put.
        if calling && (w.into.is_some() || moves_stack || self.view.arch != Arch::X64) {
            return None;
        }
        out.sort_unstable();
        out.dedup();
        out.retain(|at| !inside(*at) || self.instruction(*at).is_some_and(|i| blind(&i)));
        (!out.is_empty() && out.len() <= EXITS).then_some((out, if calling { sp } else { 0 }))
    }
}

fn near(i: &Instruction) -> bool {
    matches!(i.op0_kind(), OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64)
}
