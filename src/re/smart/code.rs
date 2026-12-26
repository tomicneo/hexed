//! What the code around the cursor means: the function, the calls, and the tricks.
//!
//! Every answer comes from one bounded walk over the current function (`trace`), so
//! claims such as "this argument is a string" are backed by data flow, not by
//! patterns in the raw bytes.
mod arm64;
mod bounds;
mod looping;
mod names;
mod trace;
mod x86;

pub use names::{compares, debug_check};

use super::{Input, Insight, Probe, RegionKind, Suggestion, survey};
use crate::{
    core::buffer::Snapshot,
    re::{
        disasm::{self, Flow},
        image::{Arch, Image, SymbolKind},
        patch::Op,
    },
};
use bounds::{Func, Pe};
use looping::{Key, XorLoop};
use std::ops::Range;
use trace::{Callee, Cc, Data, Env, Flags, Os, Table, Trace, Val, What};

/// Most code looked at for one answer.
const WINDOW: u64 = 8192;
/// How close the cursor must be to something that deserves attention from a distance.
const NEARBY: u64 = 96;
const MAX_INSIGHTS: usize = 5;

struct Ctx<'a> {
    env: Env<'a>,
    pe: Option<Pe>,
    func: Option<Func>,
    t: Trace,
    /// The cursor or the selection.
    focus: Range<u64>,
}

struct Named {
    name: String,
    /// How the name was reached, if not directly.
    via: &'static str,
    dll: String,
}

/// Build the tables that would otherwise cost the first cursor move a few milliseconds.
pub fn warm() {
    names::api_hash(0);
}

/// Name and library behind a delay-load slot. Until the first call it points at a stub that
/// loads the library, which is all the pointer itself reveals.
pub fn delay_slot(input: &Input) -> Option<Insight> {
    let img = input.image.filter(|i| i.format.starts_with("PE"))?;
    let env = Env { snap: input.snap, image: Some(&**img), arch: img.arch, os: Os::Windows, guard_check: [0; 2], guard_dispatch: [0; 2] };
    let n = img.arch.ptr_size() as u64;
    let va = img.offset_to_va(input.cursor)? / n * n;
    let (name, dll) = bounds::pe(&env)?.delayed(&env, va)?;
    let at = img.va_to_offset(va)?;
    Some(insight("layout.import", format!("Delay-load slot for {name}"), format!("Loads {dll} on the first call; until then it points at the stub that does so"), at..at + n, 0.97).with("Copy name", Suggestion::Copy(name)))
}

pub fn detect(input: &Input) -> Vec<Insight> {
    let len = input.snap.len();
    let focus = match &input.selection {
        Some(s) if s.start < s.end && s.start < len => s.start..s.end.min(len),
        _ if input.cursor < len => input.cursor..input.cursor + 1,
        _ => return vec![],
    };
    let at = if focus.contains(&input.cursor) { input.cursor } else { focus.start };
    let Some((arch, within)) = code_at(input, at) else { return vec![] };
    let (env, pe) = env(input.snap, input.image.map(|i| &**i), arch);
    if let Some(i) = jump_table(&env, pe.as_ref(), &within, at) {
        return vec![i];
    }
    let func = bounds::find(&env, pe.as_ref(), &within, at);
    let range = match &func {
        Some(f) => {
            let start = if at - f.range.start > WINDOW * 3 / 4 { at - WINDOW / 2 } else { f.range.start };
            start..f.range.end.min(start + WINDOW).min(at + WINDOW / 4)
        }
        None => at.saturating_sub(256).max(within.start)..(at + 512).min(within.end),
    };
    let range = if arch == Arch::Arm64 { range.start & !3..range.end } else { range };
    let Some(va) = env.image.map_or(Some(range.start), |i| i.offset_to_va(range.start)) else { return vec![] };
    let code = env.snap.slice(range.clone());
    let mut t = Trace::run(&env, range.start, va, &code);
    let Some(cur) = t.step_at(at) else { return vec![] };
    if !sane(&t, cur, func.as_ref()) {
        // What a loop decrypts often begins right behind it, and does not read as code yet.
        let Some(l) = looping::find(&t).into_iter().find(|l| (l.head..=l.back).contains(&cur)) else { return vec![] };
        t = Trace::run(&env, range.start, va, &code[..(t.end(l.back) - range.start) as usize]);
        if !sane(&t, cur, None) {
            return vec![];
        }
    }
    let cx = Ctx { env, pe, func, t, focus };
    let mut out = vec![];
    cx.environment(&mut out);
    cx.api_hashes(&mut out);
    cx.stack_strings(&mut out);
    cx.xor_loops(&mut out);
    cx.switches(&mut out);
    cx.syscalls(&mut out);
    cx.calls(cur, &mut out);
    cx.branches(&mut out);
    cx.cookie(&mut out);
    cx.function(at, &mut out);
    out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    // The function itself is context, not news: it goes last but never drops out.
    let at = out.iter().position(|i| i.id == "code.function");
    let func = at.map(|i| out.remove(i));
    out.truncate(MAX_INSIGHTS - func.is_some() as usize);
    out.extend(func);
    out
}

fn env<'a>(snap: &'a Snapshot, image: Option<&'a Image>, arch: Arch) -> (Env<'a>, Option<Pe>) {
    let mut env = Env { snap, image, arch, os: Os::Other, guard_check: [0; 2], guard_dispatch: [0; 2] };
    let pe = bounds::pe(&env);
    match &pe {
        Some(p) => {
            env.os = if p.kernel { Os::WindowsKernel } else { Os::Windows };
            (env.guard_check, env.guard_dispatch) = (p.guard_check, p.guard_dispatch);
        }
        // Shellcode is Windows code far more often than not.
        None if env.image.is_none_or(|i| i.format.starts_with("PE")) => env.os = Os::Windows,
        None => {}
    }
    (env, pe)
}

/// A whole function, for whoever follows all of its ways. File offsets throughout.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Body {
    pub range: Range<u64>,
    /// Parts of it that the compiler has put elsewhere.
    pub parts: Vec<Range<u64>>,
    /// Jumps through a table, and where each can go.
    pub switches: Vec<(u64, Vec<u64>)>,
    /// Where the first of those tables begins, if it lies behind the code. From there on it is data.
    pub data: u64,
}

/// The most code that is taken for one function.
const WHOLE: u64 = 0x4_0000;

/// The function around `at`, with the ways that its instructions do not say themselves.
pub fn body(snap: &Snapshot, image: Option<&Image>, arch: Arch, at: u64) -> Option<Body> {
    if !matches!(arch, Arch::X86 | Arch::X64 | Arch::Arm64) || at >= snap.len() {
        return None;
    }
    let within = match image {
        Some(i) => {
            let s = i.section_at(at).filter(|s| s.exec && s.va != 0)?;
            s.offset..s.offset.saturating_add(s.size.min(s.vsize)).min(snap.len())
        }
        None => 0..snap.len(),
    };
    if !within.contains(&at) {
        return None;
    }
    let (env, pe) = env(snap, image, arch);
    let found = |at| bounds::find(&env, pe.as_ref(), &within, at);
    let mut func = found(at)?;
    // From a part that lies elsewhere to the function it belongs to.
    if let Some(main) = func.parent.and_then(|va| env.offset(va)).and_then(found).filter(|f| f.parent.is_none()) {
        func = main;
    }
    let mut range = func.range.start..func.range.end.min(func.range.start + WHOLE);
    if arch == Arch::Arm64 {
        range.start &= !3;
    }
    let (va, code) = (func.va, snap.slice(range.clone()));
    let t = Trace::run(&env, range.start, va, &code);
    let mut out = Body { range: range.clone(), data: u64::MAX, ..Default::default() };
    for s in t.steps.iter().filter(|s| matches!(s.flow, Flow::Jump | Flow::Cond)) {
        let Some(to) = env.offset(s.to).filter(|to| within.contains(to) && !range.contains(to)) else { continue };
        if out.parts.iter().all(|p| !p.contains(&to))
            && let Some(f) = found(to).filter(|f| f.parent == Some(va))
        {
            out.parts.push(f.range);
        }
    }
    let cx = Ctx { env, pe, func: Some(func), t, focus: range.clone() };
    for (k, w) in cx.whats() {
        let What::Switch { table, cases } = w else { continue };
        let at = cx.t.offset(k);
        let Some((_, _, to, _)) = cx.ways(table, cases.map(|c| c.1), at) else { continue };
        for from in [Some(table.at), table.via].into_iter().flatten().filter_map(|va| cx.env.offset(va)).filter(|o| *o > at && range.contains(o)) {
            out.data = out.data.min(from);
        }
        out.switches.push((at, to));
    }
    Some(out)
}

/// Architecture and limits of the code that holds `at`, if it is code at all.
fn code_at(input: &Input, at: u64) -> Option<(Arch, Range<u64>)> {
    let ok = |a: Arch| matches!(a, Arch::X86 | Arch::X64 | Arch::Arm64);
    if let Some(img) = input.image {
        let s = img.section_at(at).filter(|s| s.exec && s.va != 0)?;
        // The survey may have found data inside the code section.
        let region = input.model.and_then(|m| m.region_at(at)).filter(|r| r.kind != RegionKind::Code && r.confidence > 0.9);
        let end = s.offset.saturating_add(s.size.min(s.vsize));
        return (ok(img.arch) && !img.big_endian && region.is_none() && at < end).then_some((img.arch, s.offset..end));
    }
    let m = input.model?;
    let r = m.region_at(at).filter(|r| r.kind == RegionKind::Code && r.confidence >= 0.5)?;
    let arch = m.arch.map_or(input.arch, |a| a.0);
    ok(arch).then_some((arch, r.range.clone()))
}

/// Does the walk look like code, at the cursor and around it?
fn sane(t: &Trace, cur: u32, func: Option<&Func>) -> bool {
    let exact = func.is_some_and(|f| f.confidence > 0.9);
    let bad = |r: &[trace::Step]| r.iter().filter(|s| s.flow == Flow::Invalid).count();
    let near = &t.steps[(cur as usize).saturating_sub(12)..(cur as usize + 12).min(t.steps.len())];
    if exact {
        return t.steps[cur as usize].flow != Flow::Invalid && bad(near) * 6 <= near.len();
    }
    let ends = t.steps.iter().any(|s| matches!(s.flow, Flow::Ret | Flow::Jump));
    let odd = t.x86.iter().filter(|i| x86::odd(i, true)).count();
    bad(&t.steps) == 0 && (func.is_none() || ends) && !zeros(t, cur) && odd * 64 <= t.steps.len()
}

/// `add [rax], al` over and over is what zeros decode to.
fn zeros(t: &Trace, cur: u32) -> bool {
    let near = (cur as usize).saturating_sub(4)..(cur as usize + 5).min(t.steps.len());
    let hits = match t.x86.get(near.clone()) {
        Some(r) if !r.is_empty() => r.iter().filter(|i| i.code() == iced_x86::Code::Add_rm8_r8 && i.len() == 2).count(),
        _ => t.words[near].iter().filter(|w| **w == 0).count(),
    };
    hits >= 3
}

fn quote(s: &str) -> String {
    let mut out: String = s.chars().take(48).flat_map(char::escape_default).collect();
    if s.chars().count() > 48 {
        out.push('…');
    }
    format!("\"{out}\"")
}

/// Shorten a decorated name so a title stays readable.
fn short(name: &str) -> String {
    let n = name.strip_suffix("@plt").unwrap_or(name);
    if n.chars().count() > 48 { n.chars().take(47).chain(['…']).collect() } else { n.into() }
}

fn hex(v: u64) -> String {
    if v < 10 { v.to_string() } else { format!("0x{v:X}") }
}

fn list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [a] => a.clone(),
        [head @ .., last] => format!("{} and {last}", head.join(", ")),
    }
}

fn insight(id: &'static str, title: String, detail: String, range: Range<u64>, confidence: f32) -> Insight {
    Insight { id, title, detail, range: Some(range), confidence, action: None }
}

trait Act {
    fn with(self, label: &str, s: Suggestion) -> Self;
}

impl Act for Insight {
    fn with(mut self, label: &str, s: Suggestion) -> Self {
        self.action = Some((label.into(), s));
        self
    }
}

/// Does a function begin at `va`? Cases of a switch follow the code of another case, without a
/// prologue or the padding that aligns functions.
pub(super) fn starts_function(img: &Image, snap: &Snapshot, va: u64) -> bool {
    if img.name_at(va).is_some() {
        return true;
    }
    let Some(o) = img.va_to_offset(va).filter(|&o| o > 0 && img.arch.is_x86()) else { return false };
    let b = snap.slice(o - 1..o.saturating_add(5));
    let prologue = img.arch == Arch::X86 && b.len() == 6 && (b[1..4] == [0x55, 0x8B, 0xEC] || b[1..] == [0x8B, 0xFF, 0x55, 0x8B, 0xEC]);
    prologue || va % 16 == 0 && b.first() == Some(&0xCC)
}

/// Are these the starts of functions rather than the cases of a switch?
pub(super) fn functions(img: &Image, snap: &Snapshot, targets: impl Iterator<Item = u64>) -> bool {
    let (mut n, mut hits) = (0, 0);
    for va in targets.take(16) {
        n += 1;
        hits += starts_function(img, snap, va) as usize;
    }
    hits * 2 >= n && n > 0
}

/// A run of entries that all lead back into this section: data that sits among code.
fn jump_table(env: &Env, pe: Option<&Pe>, within: &Range<u64>, at: u64) -> Option<Insight> {
    let img = env.image?;
    let base = match env.arch {
        Arch::X86 => 0,
        Arch::X64 => pe?.base,
        _ => return None,
    };
    let sec = img.section_at(at)?;
    let here = sec.va.wrapping_add(at - sec.offset);
    let target = |o: u64| -> Option<u64> {
        let v = base.wrapping_add(env.u32_at(o)? as u64);
        (within.contains(&o) && v.abs_diff(here) < 0x1_0000).then(|| img.va_to_offset(v)).flatten().filter(|t| within.contains(t))
    };
    // 32-bit compilers do not always align their tables.
    let phases = if env.arch == Arch::X86 { 4 } else { 1 };
    let slot = if phases == 1 { at - (at - sec.offset) % 4 } else { (0..phases).filter_map(|p| at.checked_sub(p)).find(|s| target(*s).is_some() && (target(s + 4).is_some() || *s >= 4 && target(s - 4).is_some()))? };
    let own = target(slot)?;
    let mut start = slot;
    while start >= within.start + 4 && slot - start < 2048 && target(start - 4).is_some() {
        start -= 4;
    }
    let mut end = slot + 4;
    while end - slot < 2048 && target(end).is_some() {
        end += 4;
    }
    let n = (end - start) / 4;
    // Real entries point at code before or after the table, never into it.
    if n < 4 || (start..end).step_by(4).filter_map(target).any(|t| (start..end).contains(&t)) {
        return None;
    }
    let va = img.offset_to_va(own)?;
    if functions(img, env.snap, (start..end).step_by(4).filter_map(target).filter_map(|o| img.offset_to_va(o))) {
        return Some(
            insight("code.table", format!("Function pointer, to 0x{va:X}"), format!("One of {n} function addresses in a row"), start..end, 0.93)
                .with("Go to function", Suggestion::Goto(own)),
        );
    }
    Some(
        insight("code.table", format!("Jump table entry, to 0x{va:X}"), format!("One of {n} code addresses in a row"), start..end, 0.95)
            .with("Go to target", Suggestion::Goto(own)),
    )
}

impl Ctx<'_> {
    fn span(&self, a: u32, b: u32) -> Range<u64> {
        self.t.offset(a)..self.t.end(b)
    }

    /// Is the cursor on this evidence, or no further away than `reach`?
    fn at(&self, r: &Range<u64>, reach: u64) -> bool {
        self.focus.start < r.end.saturating_add(reach) && r.start < self.focus.end.saturating_add(reach)
    }

    fn text(&self, step: u32) -> String {
        let mode = disasm::Mode { arch: self.env.arch, thumb: false };
        let snap = self.env.snap;
        // Decoding without the image keeps this cheap; names are added elsewhere.
        disasm::disassemble(snap, None, mode, self.t.offset(step), 1).first().map(|i| i.text()).unwrap_or_default()
    }

    fn string(&self, va: u64) -> Option<String> {
        string_at(&self.env, va)
    }

    /// Whether this can be run and looked at from here.
    fn runs(&self) -> bool {
        self.env.os == Os::Windows && self.env.image.is_some_and(|i| i.build.is_some() || i.format == "Running program") && self.env.arch != Arch::Arm64
    }

    fn name(&self, to: Callee) -> Option<Named> {
        name_of(&self.env, self.pe.as_ref(), to)
    }

    fn whats(&self) -> impl Iterator<Item = (u32, &What)> {
        self.t.events.iter().map(|e| (e.0, &e.1))
    }

    fn callee(&self, step: u32) -> Option<Named> {
        self.whats().find_map(|(k, w)| if let What::Call { to, .. } = w { (k == step).then_some(*to) } else { None }).and_then(|to| self.name(to))
    }

    fn calls(&self, cur: u32, out: &mut Vec<Insight>) {
        for (k, w) in self.whats() {
            let (to, guarded, args) = match w {
                What::Call { to, guarded, args } => (*to, *guarded, args),
                What::TailSlot(a) if self.at(&self.span(k, k), 0) => {
                    if let Some(n) = self.name(Callee::Slot(*a)) {
                        let dll = self.env.image.map_or(String::new(), |i| dll_of(i, *a));
                        let plt = self.env.image.and_then(|i| i.section_at(self.t.offset(k))).is_some_and(|s| s.name.starts_with(".plt"));
                        let whole = plt || self.func.as_ref().is_some_and(|f| f.range.end - f.range.start <= 16);
                        let title = if whole { format!("Thunk for {}", short(&n.name)) } else { format!("Tail call to {}", short(&n.name)) };
                        out.push(insight("code.thunk", title, format!("Jumps through the import slot at 0x{a:X}{}", from_dll(&dll)), self.span(k, k), 0.95).with("Copy name", Suggestion::Copy(n.name)));
                    }
                    continue;
                }
                _ => continue,
            };
            // An argument being set up for this call, with nothing in between.
            if k > cur && k - cur <= 16 && !self.at(&self.span(k, k), 0) {
                let straight = self.t.steps[cur as usize..k as usize].iter().all(|s| s.flow == Flow::Next);
                if let Some((n, v)) = args.iter().enumerate().find_map(|(n, a)| a.filter(|a| a.1 == cur).map(|a| (n, a.0)))
                    && straight
                    && let Some(f) = self.name(to).filter(|f| n < names::arity(&f.name))
                    && let Some((text, sure)) = self.describe(&f.name, n, v)
                {
                    let detail = format!("{text}, passed to the call at 0x{:X}", self.t.va(k));
                    out.push(insight("code.argument", format!("Argument {} of {}", n + 1, short(&f.name)), detail, self.span(cur, cur), if sure { 0.93 } else { 0.85 }).with("Go to call", Suggestion::Goto(self.t.offset(k))));
                }
            }
            if !self.at(&self.span(k, k), 0) {
                continue;
            }
            out.extend(self.call(k, to, guarded, args));
        }
    }

    /// Text for an argument worth mentioning, and whether its meaning is documented.
    fn describe(&self, name: &str, n: usize, v: Val) -> Option<(String, bool)> {
        let c = v.constant()?;
        names::argument(name, n, c).map(|t| (t, true)).or_else(|| self.string(c).map(|s| (s, false)))
    }

    fn call(&self, k: u32, to: Callee, guarded: bool, args: &[Option<(Val, u32)>; 6]) -> Option<Insight> {
        let span = self.span(k, k);
        if let Callee::Method { obj, disp } = to {
            let ptr = self.env.arch.ptr_size() as u32;
            if disp % ptr != 0 {
                return None;
            }
            let slot = disp / ptr;
            // Only a C++ call if the object is also the first argument.
            let this = match self.env.arch {
                Arch::X86 => return None,
                _ => args[0]?.0,
            };
            if this.ident() != obj {
                return None;
            }
            let known = match slot {
                0 => "; on a COM object that is QueryInterface",
                1 => "; on a COM object that is AddRef",
                2 => "; on a COM object that is Release",
                _ => "",
            };
            let how = if guarded { ", through the control flow guard" } else { "" };
            return Some(insight("code.virtual", format!("Virtual call, slot {slot}"), format!("Loads the vtable from the first argument and calls entry 0x{disp:X}{how}{known}"), span, 0.88));
        }
        let Some(f) = self.name(to) else {
            let Callee::Direct(va) = to else { return None };
            let detail = self.preview(va)?;
            let off = self.env.offset(va)?;
            return Some(insight("code.call", format!("Calls sub_{va:X}"), detail, span, 0.9).with("Go to function", Suggestion::Goto(off)));
        };
        if f.name == "__security_check_cookie" {
            return Some(insight("code.cookie", "Stack cookie check".into(), "Calls __security_check_cookie, which ends the process if the stack was overwritten".into(), span, 0.95));
        }
        let args = &args[..names::arity(&f.name).min(args.len())];
        let mut notes: Vec<String> = args.iter().enumerate().filter_map(|(n, a)| Some(format!("argument {} is {}", n + 1, self.describe(&f.name, n, (*a)?.0)?.0))).collect();
        if let Some(does) = names::notable(&f.name) {
            notes.insert(0, does.into());
        }
        if notes.is_empty() || !f.via.is_empty() {
            let dll = match (to, self.env.image) {
                (Callee::Slot(a), Some(img)) if f.dll.is_empty() => dll_of(img, a),
                _ => f.dll.clone(),
            };
            let origin = from_dll(&dll);
            notes.push(match (to, f.via) {
                (Callee::Direct(_), "") => "named by this file's own symbols".into(),
                (_, "") => format!("import{origin}"),
                (_, via) => format!("{via}{origin}"),
            });
        }
        let mut detail = notes.join("; ");
        if let Some(c) = detail.get(..1) {
            detail = c.to_uppercase() + &detail[1..];
        }
        let data = args.iter().flatten().filter_map(|a| a.0.constant()).find(|c| self.string(*c).is_some()).and_then(|c| self.env.offset(c));
        if data.is_some() && names::compares(&f.name) && self.runs() {
            let what = format!("{}: {detail}", short(&f.name));
            return Some(insight("code.call", "Compares with a constant text".into(), what, span, 0.95).with("Log both", Suggestion::Probe(Probe::LogBoth(self.t.va(k)))));
        }
        let i = insight("code.call", format!("Calls {}", short(&f.name)), detail, span, 0.95);
        Some(match data {
            Some(o) => i.with("Go to string", Suggestion::Goto(o)),
            None => i.with("Copy name", Suggestion::Copy(f.name)),
        })
    }

    /// What an unnamed function does, judged by the first things it calls and mentions.
    fn preview(&self, va: u64) -> Option<String> {
        let off = self.env.offset(va)?;
        let sec = self.env.image?.section_at(off).filter(|s| s.exec)?;
        let f = bounds::find(&self.env, self.pe.as_ref(), &(sec.offset..sec.offset.saturating_add(sec.size)), off)?;
        if f.va != va {
            return None;
        }
        let t = Trace::run(&self.env, off, va, &self.env.snap.slice(off..f.range.end.min(off + 1024)));
        summary(&self.env, self.pe.as_ref(), &t)
    }

    /// Condition under which a branch is taken, in terms of what was tested.
    fn condition(&self, cc: Cc, on: &Flags) -> Option<String> {
        let what = match on.a {
            Val::Ret(k) => format!("{} returned", short(&self.callee(k)?.name)),
            _ => return None,
        };
        let zero = on.test && on.a == on.b || on.b == Val::Const(0) && !on.test;
        Some(match (zero, cc, on.b) {
            (true, Cc::Eq | Cc::BelowEq, _) => format!("{what} 0"),
            (true, Cc::Ne | Cc::Above, _) => format!("{what} non-zero"),
            (true, Cc::Neg | Cc::Less, _) => format!("{what} a negative value"),
            (true, Cc::Pos | Cc::GreaterEq, _) => format!("{what} zero or more"),
            (false, _, Val::Const(c)) if !on.test => {
                let c = if matches!(c, 0xFFFF_FFFF | 0xFFFF_FFFF_FFFF_FFFF) { "-1".into() } else { hex(c) };
                match cc {
                    Cc::Eq => format!("{what} {c}"),
                    Cc::Ne => format!("{what} anything but {c}"),
                    Cc::Above | Cc::Greater => format!("{what} more than {c}"),
                    Cc::Below | Cc::Less => format!("{what} less than {c}"),
                    Cc::AboveEq | Cc::GreaterEq => format!("{what} at least {c}"),
                    Cc::BelowEq | Cc::LessEq => format!("{what} at most {c}"),
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    fn branches(&self, out: &mut Vec<Insight>) {
        for (k, w) in self.whats() {
            let What::Branch { cc, on } = w else { continue };
            let from = if k - on.step <= 3 { on.step } else { k };
            let span = self.span(from, k);
            if !self.at(&span, 0) {
                continue;
            }
            let when = self.condition(*cc, on);
            let to = self.t.steps[k as usize].to;
            let dest = self.t.step_of_va(to);
            // First notable call on a straight path from here.
            let path = |mut i: u32, stop: Option<u32>| -> Option<(u32, String, &'static str)> {
                for _ in 0..24 {
                    if Some(i) == stop || i as usize >= self.t.steps.len() {
                        return None;
                    }
                    match self.t.steps[i as usize].flow {
                        Flow::Next => {}
                        Flow::Call => {
                            if let Some(n) = self.callee(i)
                                && let Some(does) = names::notable(&n.name)
                            {
                                return Some((i, n.name, does));
                            }
                        }
                        _ => return None,
                    }
                    i += 1;
                }
                None
            };
            let fall = path(k + 1, dest.filter(|d| *d > k));
            let jump = dest.and_then(|d| path(d, None));
            let taken = when.as_ref().map_or("When taken".to_string(), |w| format!("Taken when {w}"));
            let guard = match (&fall, &jump) {
                (Some(f), Some(j)) if f.0 == j.0 => None,
                (Some((s, n, does)), _) => Some((*s, format!("Skips {}", short(n)), format!("{taken}, it avoids the call at 0x{:X}, which {does}", self.t.va(*s)))),
                (None, Some((s, n, does))) => Some((*s, format!("Leads to {}", short(n)), format!("{taken}, it reaches the call at 0x{:X}, which {does}", self.t.va(*s)))),
                _ => None,
            };
            if let Some((s, title, detail)) = guard {
                out.push(insight("code.guard", title, detail, span, 0.9).with("Go to call", Suggestion::Goto(self.t.offset(s))));
            } else if let (Some(when), Val::Ret(c)) = (when, on.a)
                && let Some(n) = self.callee(c)
            {
                let i = insight("code.result", format!("Tests the result of {}", short(&n.name)), format!("Taken when {when}"), span, 0.92);
                out.push(i.with("Go to call", Suggestion::Goto(self.t.offset(c))));
            }
        }
    }

    fn environment(&self, out: &mut Vec<Insight>) {
        let wide = self.env.arch.ptr_size() == 8;
        let kernel = self.env.os == Os::WindowsKernel;
        // Things worth noticing from a short distance; the rest only under the cursor.
        let mut push = |k0: u32, k: u32, id, title: String, detail: String, confidence: f32, loud: bool| {
            let r = self.span(k0, k);
            if self.at(&r, 0) {
                out.push(insight(id, title, detail, r, confidence));
            } else if loud && self.at(&r, NEARBY) {
                let i = insight(id, title, detail, r.clone(), confidence - 0.1);
                out.push(i.with("Go to it", Suggestion::Goto(r.start)));
            }
        };
        let mut clock: Option<u32> = None;
        for (k, w) in self.whats() {
            match *w {
                What::Peb { field, write } if !kernel => {
                    let Some((field, mut debug)) = names::peb(field, wide) else { continue };
                    // Windows itself reads many flags from here; a debugger leaves 0x70.
                    debug &= !write && (field != "NtGlobalFlag" || self.masks(k, 0x70));
                    let how = format!("`{}`", self.text_near(k));
                    let detail = match field {
                        "Ldr" => format!("{how} starts a walk over the loaded modules, the way to find APIs without imports"),
                        "BeingDebugged" => format!("{how} is what IsDebuggerPresent does, without the call"),
                        "NtGlobalFlag" if debug => format!("{how}, then tests the heap flags 0x70 that are set when a debugger starts the process"),
                        _ => how,
                    };
                    push(k, k, if debug { "code.antidebug" } else { "code.peb" }, format!("{} PEB.{field}", if write { "Writes" } else { "Reads" }), detail, 0.93, debug);
                }
                What::Teb { field: o, write } => {
                    if let Some(field) = names::teb(o, wide, kernel) {
                        let title = format!("{} {}{field}", if write { "Writes" } else { "Reads" }, if kernel { "" } else { "TEB." });
                        let detail = names::inlined(field, write).map_or(format!("`{}`", self.text_near(k)), |n| format!("`{}` is an inlined {n}", self.text_near(k)));
                        push(k, k, "code.teb", title, detail, 0.95, false);
                    }
                }
                What::Shared(o) => {
                    if let Some((field, debug)) = names::shared(o) {
                        let detail = if debug { "Non-zero while a kernel debugger is attached".into() } else { format!("Offset 0x{o:X} of the page the kernel maps into every process") };
                        push(k, k, if debug { "code.antidebug" } else { "code.shared" }, format!("KUSER_SHARED_DATA.{field}"), detail, 0.95, debug);
                    }
                }
                What::Cpuid(Some(leaf)) => {
                    if let Some(about) = names::cpuid(leaf) {
                        let hv = leaf >> 8 == 0x40_0000;
                        push(k, k, if hv { "code.antivm" } else { "code.cpuid" }, format!("CPUID leaf {}, {about}", hex(leaf as u64)), "Leaf number loaded into eax just before".into(), 0.95, hv);
                    }
                }
                What::Hypervisor => push(k, k, "code.antivm", "Hypervisor check".into(), "Tests bit 31 of ecx from CPUID leaf 1, which is set inside a virtual machine".into(), 0.95, true),
                What::Clock => {
                    if let Some(first) = clock
                        && self.compares_clock(first, k)
                    {
                        push(first, k, "code.timing", "Measures elapsed cycles".into(), format!("Reads the cycle counter at 0x{:X} and 0x{:X} and compares the difference; delays, profiling and debugger checks do this", self.t.va(first), self.t.va(k)), 0.85, false);
                    }
                    clock = Some(k);
                }
                What::Interrupt(0x29, code) => {
                    let reason = code.constant().and_then(names::fast_fail);
                    let detail = match (code.constant(), reason) {
                        (Some(c), Some(_)) if kernel => format!("Code {c}; stops the system with a bug check, bypassing every exception handler"),
                        (Some(c), Some(_)) => format!("Code {c}; ends the process at once, bypassing every exception handler"),
                        _ => continue,
                    };
                    push(k.saturating_sub(1), k, "code.fastfail", format!("Fast fail, {}", reason.unwrap_or_default()), detail, 0.95, false);
                }
                What::Interrupt(0x2D, _) if self.settled(k) => push(k, k, "code.antidebug", "Debugger trap, int 2Dh".into(), "Raises a breakpoint exception that an attached debugger swallows, skipping a byte".into(), 0.85, true),
                What::Interrupt(1, _) if k > 0 && self.settled(k) => push(k, k, "code.antidebug", "Debugger trap, icebp".into(), "Raises a single-step exception that an attached debugger swallows".into(), 0.78, true),
                What::Call { to: to @ (Callee::Slot(_) | Callee::Direct(_)), ref args, .. } => {
                    if !self.at(&self.span(k, k), NEARBY) {
                        continue;
                    }
                    let Some(n) = self.name(to) else { continue };
                    let arg = args.iter().enumerate().take(names::arity(&n.name)).find_map(|(i, a)| names::argument(&n.name, i, (*a)?.0.constant()?));
                    let Some(does) = names::debug_check(&n.name, arg.as_deref()) else { continue };
                    let what = arg.map_or(short(&n.name), |a| format!("{}, {a}", short(&n.name)));
                    let debugger = matches!(&*n.name, "IsDebuggerPresent" | "CheckRemoteDebuggerPresent");
                    if debugger && self.calls_any(&["OutputDebugStringW", "OutputDebugStringA", "DebugBreak"]) {
                        push(k, k, "code.crash", "Debug output, not a debugger check".into(), format!("{what} decides whether this function sends its message to OutputDebugString"), 0.85, false);
                    } else if debugger && self.calls_any(&["UnhandledExceptionFilter", "SetUnhandledExceptionFilter"]) {
                        push(k, k, "code.crash", "Crash handler, not a debugger check".into(), format!("{what} is called next to the unhandled exception filter, as the C runtime does before it aborts"), 0.9, false);
                    } else {
                        push(k, k, "code.antidebug", format!("Debugger check, {}", short(&n.name)), format!("{what} {does}"), 0.93, true);
                    }
                }
                _ => {}
            }
        }
    }

    /// Is step `k` surely an instruction? Trap opcodes are single bytes that turn up anywhere in
    /// encrypted code, which some programs keep next to the plain kind.
    fn settled(&self, k: u32) -> bool {
        let near = (k as usize).saturating_sub(12)..(k as usize + 13).min(self.t.steps.len());
        let strange = self.t.steps[near.clone()].iter().any(|s| s.flow == Flow::Invalid) || self.t.x86.get(near).is_some_and(|r| r.iter().any(|i| x86::odd(i, true)));
        let at = self.t.offset(k);
        let b = self.env.snap.slice(at.saturating_sub(256)..at + 256);
        !strange && (b.len() < 256 || survey::excess(&crate::core::stats::histogram(&b)) > 1.0)
    }

    fn text_near(&self, k: u32) -> String {
        // Only the insight that is shown pays for formatting.
        if self.at(&self.span(k, k), NEARBY) { self.text(k) } else { String::new() }
    }

    /// Is the value loaded here, or tested here, masked with `mask` right away?
    fn masks(&self, k: u32, mask: u64) -> bool {
        let k = k as usize;
        let x86 = self.t.x86.get(k..(k + 5).min(self.t.x86.len())).unwrap_or_default();
        let hit = |i: &iced_x86::Instruction| {
            use iced_x86::Mnemonic as M;
            matches!(i.mnemonic(), M::And | M::Test | M::Cmp) && i.op_count() == 2 && i.op1_kind() != iced_x86::OpKind::Register && i.op1_kind() != iced_x86::OpKind::Memory && i.immediate(1) == mask
        };
        x86.iter().any(hit)
    }

    fn calls_any(&self, names: &[&str]) -> bool {
        self.whats().any(|(_, w)| {
            let What::Call { to, .. } = w else { return false };
            self.name(*to).is_some_and(|n| names.contains(&&*n.name))
        })
    }

    fn compares_clock(&self, a: u32, b: u32) -> bool {
        use iced_x86::Mnemonic as M;
        let has = |r: Range<usize>, f: &dyn Fn(M) -> bool| self.t.x86.get(r.start..r.end.min(self.t.x86.len())).is_some_and(|r| r.iter().any(|i| f(i.mnemonic())));
        let b = b as usize;
        b - a as usize <= 128 && has(b..b + 12, &|m| m == M::Sub) && has(b..b + 16, &|m| m == M::Cmp) && has(b..b + 18, &|m| matches!(m, M::Ja | M::Jae | M::Jb | M::Jbe | M::Jg | M::Jge | M::Jl | M::Jle))
    }

    fn api_hashes(&self, out: &mut Vec<Insight>) {
        for (k, w) in self.whats() {
            let What::Imm(v) = *w else { continue };
            let span = self.span(k, k);
            if v >> 32 != 0 || !self.at(&span, NEARBY) {
                continue;
            }
            let Some((name, algo)) = names::api_hash(v as u32) else { continue };
            if out.iter().filter(|i| i.id == "code.apihash").count() >= 3 {
                break;
            }
            let here = self.at(&span, 0);
            let i = insight("code.apihash", format!("API hash of {name}"), format!("0x{v:08X} is {algo}"), span.clone(), if here { 0.97 } else { 0.87 });
            out.push(if here { i.with("Copy name", Suggestion::Copy(name.into())) } else { i.with("Go to it", Suggestion::Goto(span.start)) });
        }
    }

    fn stack_strings(&self, out: &mut Vec<Insight>) {
        let mut from = 0;
        for &to in &self.t.marks {
            let group = &self.t.stores[from.min(to)..to];
            from = to;
            for s in strings_in(&self.env, group) {
                let r = self.span(s.first, s.last);
                if !self.at(&r, NEARBY) || out.iter().any(|i| i.title.contains(&s.text)) {
                    continue;
                }
                let here = self.at(&r, 0);
                let verb = if s.xored { "Decrypts to" } else { "Stack string" };
                let how = match (s.xored, s.stores) {
                    (true, _) => "Two constants XORed together on the stack".to_string(),
                    (false, 1) => "Written to the stack as one constant".to_string(),
                    (false, n) => format!("Assembled on the stack by {n} writes of constants"),
                };
                let kind = if s.wide { ", UTF-16" } else { "" };
                let i = insight("code.stackstring", format!("{verb} {}", quote(&s.text)), format!("{how}{kind}{}", if s.more { "; the rest is not constant" } else { "" }), r, s.confidence - if here { 0.0 } else { 0.1 });
                out.push(i.with("Copy text", Suggestion::Copy(s.text)));
            }
        }
    }

    fn xor_loops(&self, out: &mut Vec<Insight>) {
        for l in looping::find(&self.t) {
            let r = self.span(l.head, l.back);
            if !self.at(&r, NEARBY) {
                continue;
            }
            out.push(self.xor_loop(&l, r));
        }
    }

    fn xor_loop(&self, l: &XorLoop, r: Range<u64>) -> Insight {
        let here = self.at(&r, 0);
        let evidence = format!("`{}` at 0x{:X}", self.text(l.xor), self.t.va(l.xor));
        let place = if l.in_place { "in place" } else { "into another buffer" };
        let (title, mut detail, mut confidence) = match l.key {
            Key::Const { bytes, len } => {
                let k = &bytes[..len as usize];
                let shown: String = k.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ");
                // 36 pads the inner hash, 5C the outer one, and 6A turns the first into the second.
                if matches!(k, [0x36 | 0x5C | 0x6A]) {
                    (format!("HMAC key padding, XOR {shown}"), format!("{evidence} mixes the padding constant into the key block"), 0.9)
                } else {
                    (format!("XOR loop, key {shown}"), format!("{evidence} rewrites a buffer {place}"), 0.93)
                }
            }
            Key::Buffer { at, len } => {
                let size = len.map_or(String::new(), |n| format!("{n}-byte "));
                let whence = match at {
                    Some(Val::Const(va)) if self.env.offset(va).is_some() => format!(" at 0x{va:X}"),
                    _ => String::new(),
                };
                let title = if len.is_some() || !whence.is_empty() { format!("XOR loop, {size}key{whence}") } else { "XOR of two buffers".into() };
                (title, format!("{evidence} combines the data with a second buffer, {place}"), 0.82)
            }
            Key::Register(_) => ("XOR loop, fixed key".into(), format!("{evidence} rewrites a buffer {place}; the key is set before the loop"), 0.85),
            Key::Changing => ("XOR loop, changing key".into(), format!("{evidence} rewrites a buffer {place}; the key is recomputed on each pass"), 0.75),
        };
        if !here {
            confidence -= 0.1;
        }
        let start = l.data.and_then(Val::constant).and_then(|va| self.env.offset(va));
        let mut action = Some(if self.runs() && self.t.steps[l.back as usize].flow == Flow::Cond {
            // Where the loop ends, everything has been worked out.
            ("Run past it".to_string(), Suggestion::Probe(Probe::RunPast(self.t.va(l.back) + self.t.end(l.back) - self.t.offset(l.back))))
        } else {
            ("Select loop".to_string(), Suggestion::Select(r.clone()))
        });
        let code = |va: u64| self.env.image.and_then(|i| i.section_of(va)).is_some_and(|s| s.exec);
        let title = if l.in_place && l.data.and_then(Val::constant).is_some_and(code) { title.replacen("XOR loop", "Self-decrypting loop", 1) } else { title };
        if let (Some(at), Some(n)) = (start, l.count)
            && at + n <= self.env.snap.len()
        {
            detail += &format!(", {n} bytes from 0x{at:X}");
            if let Key::Const { bytes, len } = l.key {
                action = Some(("Decrypt it".into(), Suggestion::Decode { range: at..at + n, op: Op::Xor, key: bytes[..len as usize].to_vec() }));
            } else if !self.runs() {
                action = Some(("Select data".into(), Suggestion::Select(at..at + n)));
            }
        }
        Insight { action, ..insight("code.xorloop", title, detail, r, confidence) }
    }

    fn switches(&self, out: &mut Vec<Insight>) {
        for (k, w) in self.whats() {
            let What::Switch { table, cases } = w else { continue };
            let r = self.span(cases.map_or(k, |c| c.0), k);
            if !self.at(&r, 0) {
                continue;
            }
            out.extend(self.switch(table, cases.map(|c| c.1), r));
        }
    }

    /// Where a jump through a table at the offset `near` can go: how many cases there are, how many entries,
    /// the different places in order, and how sure that is.
    fn ways(&self, t: &Table, cases: Option<u64>, near: u64) -> Option<(u64, u64, Vec<u64>, f32)> {
        let img = self.env.image;
        let start = self.env.offset(t.at)?;
        let home = self.func.as_ref().map(|f| f.range.clone());
        let entry = |i: u64| -> Option<u64> {
            let at = start + i * t.size as u64;
            let b = self.env.snap.slice(at..at + t.size as u64);
            let mut w = [0; 8];
            w[..b.len()].copy_from_slice(&b);
            (b.len() == t.size as usize).then_some(())?;
            let raw = u64::from_le_bytes(w);
            let n = 64 - 8 * t.size as u32;
            let v = if t.signed { ((raw << n) as i64 >> n) as u64 } else { raw };
            let va = t.base.wrapping_add(v << t.shift);
            let va = if self.env.arch == Arch::X86 { va as u32 as u64 } else { va };
            let off = self.env.offset(va)?;
            // A known case count allows cold cases that live far away.
            let far = cases.is_some() || off.abs_diff(near) < 0x1_0000;
            let ok = home.as_ref().is_some_and(|h| h.contains(&off)) || far && img.is_none_or(|i| i.section_at(off).is_some_and(|s| s.exec));
            ok.then_some(off)
        };
        let (count, slots, confidence) = match (cases, t.via) {
            (Some(n @ 2..=4096), Some(map)) => {
                let m = self.env.offset(map)?;
                let b = self.env.snap.slice(m..m + n);
                let top = *b.iter().max().filter(|_| b.len() as u64 == n)? as u64 + 1;
                (n, top, 0.95)
            }
            (Some(n @ 2..=4096), None) => (n, n, 0.95),
            // The byte map follows the table, so the gap between them is its size.
            (None, Some(map)) if map > t.at && map - t.at <= 1024 => ((map - t.at) / t.size as u64, (map - t.at) / t.size as u64, 0.85),
            (None, None) => {
                let n = (0..512).take_while(|&i| entry(i).is_some()).count() as u64;
                (n, n, 0.7)
            }
            _ => return None,
        };
        if slots < 2 {
            return None;
        }
        let mut to: Vec<u64> = (0..slots).map(entry).collect::<Option<_>>()?;
        to.sort_unstable();
        to.dedup();
        (to.len() > 1).then_some((count, slots, to, confidence))
    }

    fn switch(&self, t: &Table, cases: Option<u64>, r: Range<u64>) -> Option<Insight> {
        let (count, slots, to, confidence) = self.ways(t, cases, r.start)?;
        let start = self.env.offset(t.at)?;
        let table = start..start + slots * t.size as u64;
        let title = match (cases, t.via) {
            (Some(_), _) => format!("Switch with {count} cases"),
            (None, Some(_)) => format!("Switch with {} targets", to.len()),
            _ => format!("Switch with about {count} cases"),
        };
        let via = if t.via.is_some() { ", picked by a byte map" } else { "" };
        let detail = format!("{} different targets through the table at 0x{:X}{via}", to.len(), t.at);
        Some(insight("code.switch", title, detail, r, confidence).with("Select table", Suggestion::Select(table)))
    }

    fn syscalls(&self, out: &mut Vec<Insight>) {
        let f = self.func.as_ref();
        let name = f.and_then(|f| self.env.image?.name_at(f.va)).filter(|n| !n.starts_with("sub_"));
        let stub = f.is_some_and(|f| f.range.end - f.range.start <= 48);
        let native = name.filter(|n| n.starts_with("Nt") || n.starts_with("Zw"));
        for (k, w) in self.whats() {
            let What::Syscall(Some(nr)) = *w else { continue };
            let r = match f {
                Some(f) if stub => f.range.clone(),
                _ => self.span(k, k),
            };
            if !self.at(&r, 0) {
                continue;
            }
            if self.env.os == Os::Other {
                let what = names::linux_syscall(nr, self.env.arch == Arch::Arm64);
                if let Some(n) = what {
                    out.push(insight("code.syscall", format!("System call {nr}, {n}"), format!("Number {nr} is {n} on Linux {}", self.env.arch.label()), r, 0.93));
                }
                continue;
            }
            let table = if nr >= 0x1000 { "win32k service" } else { "kernel service" };
            let who = name.map_or(String::new(), |n| format!(", {}", short(n)));
            let i = match native {
                Some(_) => insight("code.syscall", format!("System call 0x{nr:X}{who}"), format!("Stub for a {table}; the number differs between Windows builds"), r, 0.97),
                None if self.env.image.is_some_and(|i| i.name_at(self.t.va(0)).is_some()) && name.is_some() => {
                    insight("code.syscall", format!("System call 0x{nr:X}{who}"), format!("Enters the kernel directly for a {table}"), r, 0.95)
                }
                None => insight("code.syscall", format!("Direct system call 0x{nr:X}"), format!("Enters the kernel for a {table} without going through ntdll, which hides it from user-mode hooks"), r, 0.88),
            };
            out.push(i.with("Copy number", Suggestion::Copy(format!("0x{nr:X}"))));
            return;
        }
        // 32-bit stubs reach the kernel through a call, not an instruction we can see.
        if self.env.arch == Arch::X86
            && let (Some(n), Some(f), true) = (native, f, stub)
            && let Some(i) = self.t.x86.first()
            && i.code() == iced_x86::Code::Mov_r32_imm32
            && i.op0_register() == iced_x86::Register::EAX
        {
            // The high half carries WOW64 dispatch hints.
            let nr = i.immediate32() & 0xFFFF;
            let i = insight("code.syscall", format!("System call 0x{nr:X}, {}", short(n)), "WOW64 stub; the number differs between Windows builds".into(), f.range.clone(), 0.95);
            out.push(i.with("Copy number", Suggestion::Copy(format!("0x{nr:X}"))));
        }
    }

    fn cookie(&self, out: &mut Vec<Insight>) {
        let Some(cookie) = self.pe.as_ref().map(|p| p.cookie).filter(|c| *c != 0) else { return };
        for (k, w) in self.whats() {
            if !matches!(w, What::Data(a) if *a == cookie) || k as usize + 1 >= self.t.steps.len() || k > 48 {
                continue;
            }
            let last = (k + 2).min(self.t.steps.len() as u32 - 1);
            let mixes = self.t.x86.get(k as usize + 1).is_some_and(|i| i.mnemonic() == iced_x86::Mnemonic::Xor && i.op_count() == 2 && matches!(i.op1_register().full_register(), iced_x86::Register::RSP | iced_x86::Register::RBP));
            let r = self.span(k, last);
            if mixes && self.at(&r, 0) {
                let i = insight("code.cookie", "Stack cookie setup".into(), format!("__security_cookie at 0x{cookie:X} is mixed with the frame address and stored above the locals"), r, 0.95);
                out.push(match self.env.offset(cookie) {
                    Some(o) => i.with("Go to cookie", Suggestion::Goto(o)),
                    None => i,
                });
                return;
            }
        }
    }

    fn function(&self, at: u64, out: &mut Vec<Insight>) {
        let Some(f) = &self.func else { return };
        let img = self.env.image;
        let size = f.range.end - f.range.start;
        let own = img.and_then(|i| i.name_at(f.va)).filter(|n| !n.starts_with("sub_"));
        let back = if at == f.range.start { String::new() } else { format!("+{:X}", at.saturating_sub(f.range.start)) };
        let title = match (own, f.parent) {
            (Some(n), _) => format!("{}{}", short(n), back),
            (None, Some(p)) => {
                let n = img.and_then(|i| i.name_at(p)).map_or(format!("sub_{p:X}"), short);
                format!("Part of {n}, split off")
            }
            (None, None) => format!("sub_{:X}{back}", f.va),
        };
        let mut detail = format!("{} bytes, bounds from {}", grouped(size), f.how);
        if let Some(s) = summary(&self.env, self.pe.as_ref(), &self.t) {
            detail = format!("{s}; {detail}");
        }
        let i = insight("code.function", title, detail, f.range.clone(), f.confidence);
        out.push(match f.parent.and_then(|p| self.env.offset(p)) {
            Some(o) => i.with("Go to main part", Suggestion::Goto(o)),
            None => i.with("Select function", Suggestion::Select(f.range.clone())),
        });
    }
}

/// Thousands apart, so that sizes read at a glance.
fn grouped(n: u64) -> String {
    let s = n.to_string();
    let cut = |(i, c): (usize, char)| [(i > 0 && (s.len() - i) % 3 == 0).then_some(','), Some(c)];
    s.chars().enumerate().flat_map(cut).flatten().collect()
}

fn from_dll(dll: &str) -> String {
    if dll.is_empty() { String::new() } else { format!(" from {dll}") }
}

/// The most telling calls and strings of a function, or `None` if there are none.
fn summary(env: &Env, pe: Option<&Pe>, t: &Trace) -> Option<String> {
    let mut calls: Vec<(bool, String)> = vec![];
    let mut texts: Vec<String> = vec![];
    let (mut looked, mut asked) = (0, 0);
    for (_, w) in &t.events {
        match w {
            What::Call { to, .. } if asked < 64 => {
                asked += 1;
                if let Some(n) = name_of(env, pe, *to).filter(|n| !boring(&n.name)) {
                    let s = short(&n.name);
                    if !calls.iter().any(|c| c.1 == s) {
                        calls.push((names::notable(&n.name).is_none(), s));
                    }
                }
            }
            What::Data(va) if texts.len() < 2 && looked < 48 => {
                looked += 1;
                if let Some(s) = string_at(env, *va).filter(|s| s.len() >= 7 && !texts.contains(s)) {
                    texts.push(s);
                }
            }
            _ => {}
        }
    }
    // Notable calls first, otherwise in order of appearance.
    calls.sort_by_key(|c| c.0);
    let calls: Vec<String> = calls.into_iter().take(3).map(|c| c.1).collect();
    match (calls.is_empty(), texts.is_empty()) {
        (true, true) => None,
        (false, true) => Some(format!("Calls {}", list(&calls))),
        (true, false) => Some(format!("Mentions {}", list(&texts))),
        (false, false) => Some(format!("Calls {}; mentions {}", list(&calls), list(&texts))),
    }
}

/// Helpers that every function uses and that say nothing about it.
fn boring(name: &str) -> bool {
    let n = name.strip_suffix("@plt").unwrap_or(name);
    let n = n.strip_prefix("_o_").unwrap_or(n);
    matches!(
        n,
        "__security_check_cookie" | "_guard_dispatch_icall" | "__chkstk" | "_chkstk" | "__stack_chk_fail" | "entry" | "GetLastError" | "SetLastError" | "GetProcessHeap" | "HeapAlloc" | "HeapFree" | "HeapReAlloc" | "HeapSize"
            | "RtlAllocateHeap" | "RtlFreeHeap" | "LocalAlloc" | "LocalFree" | "GlobalFree" | "CloseHandle" | "memset" | "memcpy" | "memmove" | "memcmp" | "memcpy_s" | "memmove_s" | "free" | "malloc" | "calloc" | "realloc"
            | "GetCurrentThreadId" | "GetCurrentProcessId" | "GetCurrentProcess" | "GetCurrentThread" | "EnterCriticalSection" | "LeaveCriticalSection" | "RtlEnterCriticalSection" | "RtlLeaveCriticalSection"
            | "AcquireSRWLockExclusive" | "ReleaseSRWLockExclusive" | "AcquireSRWLockShared" | "ReleaseSRWLockShared" | "SysFreeString" | "RtlNtStatusToDosError" | "wcslen" | "strlen" | "_CxxThrowException" | "RtlDllShutdownInProgress"
    ) || n.starts_with("??")
}

fn name_of(env: &Env, pe: Option<&Pe>, to: Callee) -> Option<Named> {
    let img = env.image?;
    let plain = |va: u64| img.name_at(va).filter(|n| !n.starts_with("sub_") && *n != "entry").map(str::to_string);
    let slot = |a: u64, via: &'static str| -> Option<Named> {
        if let Some(name) = plain(a) {
            return Some(by_number(img, a).unwrap_or(Named { name, via, dll: String::new() }));
        }
        let (name, dll) = pe?.delayed(env, a)?;
        Some(Named { name, via: "delay-loaded import", dll })
    };
    match to {
        Callee::Slot(a) => slot(a, ""),
        Callee::Direct(va) => {
            if let Some(name) = plain(va) {
                return Some(Named { name, via: "", dll: String::new() });
            }
            let mut va = va;
            for _ in 0..3 {
                let off = env.offset(va)?;
                let b = env.snap.slice(off..off + 12);
                let rel = |i: usize| Some(i32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
                if env.arch == Arch::Arm64 {
                    // adrp x16; ldr x16, [x16, #n]; br x16
                    let w = |i: usize| Some(u32::from_le_bytes(b.get(i * 4..i * 4 + 4)?.try_into().ok()?));
                    let (p, l, j) = (w(0)?, w(1)?, w(2)?);
                    if p & 0x9F00_0000 != 0x9000_0000 || l & 0xFFC0_0000 != 0xF940_0000 || j & 0xFFFF_FC1F != 0xD61F_0000 {
                        return None;
                    }
                    let page = ((((p >> 5 & 0x7FFFF) << 2 | p >> 29 & 3) << 11) as i32 >> 11) as i64;
                    return slot((va & !0xFFF).wrapping_add((page << 12) as u64) + (l >> 10 & 0xFFF) as u64 * 8, "through a thunk");
                }
                let wide = env.arch == Arch::X64;
                let mem = |i: usize, n: u64| Some(if wide { (va + n).wrapping_add(rel(i)? as u64) } else { rel(i)? as u32 as u64 });
                match *b {
                    [0xFF, 0x25, ..] => return slot(mem(2, 6)?, "through a thunk"),
                    [0x48, 0xFF, 0x25, ..] if wide => return slot(mem(3, 7)?, "through a thunk"),
                    [0x48, 0x3B, 0x0D, ..] if wide && pe?.cookie == mem(3, 7)? => return Some(Named { name: "__security_check_cookie".into(), via: "", dll: String::new() }),
                    [0x3B, 0x0D, ..] if !wide && pe?.cookie == mem(2, 6)? => return Some(Named { name: "__security_check_cookie".into(), via: "", dll: String::new() }),
                    [0xE9, ..] => {
                        va = (va + 5).wrapping_add(rel(1)? as u64);
                        if let Some(name) = plain(va) {
                            return Some(Named { name, via: "through a thunk", dll: String::new() });
                        }
                    }
                    _ => return None,
                }
            }
            None
        }
        _ => None,
    }
}

fn dll_of(img: &Image, slot: u64) -> String {
    img.symbols.iter().find(|s| s.va == slot && s.kind == SymbolKind::Import).map_or(String::new(), |s| s.detail.clone())
}

/// Imports without a name are listed as `ORDINAL n`.
fn by_number(img: &Image, slot: u64) -> Option<Named> {
    let n: u32 = img.name_at(slot)?.strip_prefix("ORDINAL ")?.parse().ok()?;
    let dll = dll_of(img, slot);
    let name = names::ordinal(&dll, n).map_or_else(|| format!("{} #{n}", dll.rsplit_once('.').map_or(&*dll, |d| d.0)), Into::into);
    Some(Named { name, via: "", dll })
}

/// A string literal at `va`, quoted, if there plausibly is one.
fn string_at(env: &Env, va: u64) -> Option<String> {
    let off = env.offset(va)?;
    if env.image.is_some_and(|i| i.section_at(off).is_none_or(|s| s.name == "headers")) {
        return None;
    }
    let b = env.snap.slice(off..off + 128);
    let ok = |c: u8| (0x20..0x7F).contains(&c) || matches!(c, b'\n' | b'\r' | b'\t');
    let narrow = b.iter().take_while(|c| ok(**c)).count();
    let wide = b.chunks_exact(2).take_while(|c| c[1] == 0 && ok(c[0])).count();
    let word = |s: &[u8]| s.iter().filter(|c| c.is_ascii_alphanumeric()).count() * 2 >= s.len();
    // Rust and Go do not terminate their strings, so a long run is enough.
    if narrow >= 4 && (b.get(narrow) == Some(&0) || narrow >= 12) {
        let s = &b[..narrow];
        return word(s).then(|| quote(&s.iter().map(|&c| c as char).collect::<String>()));
    }
    if wide >= 3 && (b.get(wide * 2..wide * 2 + 2) == Some(&[0, 0]) || wide >= 12) {
        let s: Vec<u8> = b.chunks_exact(2).take(wide).map(|c| c[0]).collect();
        return word(&s).then(|| format!("L{}", quote(&s.iter().map(|&c| c as char).collect::<String>())));
    }
    None
}

struct StackString {
    text: String,
    wide: bool,
    xored: bool,
    first: u32,
    last: u32,
    stores: usize,
    confidence: f32,
    /// More text follows that comes from somewhere we cannot see.
    more: bool,
}

/// Text that a run of constant stores leaves in memory.
fn strings_in(env: &Env, stores: &[trace::Store]) -> Vec<StackString> {
    // Constants are what we are after; most groups have none.
    // Addresses can look like text when a 32-bit image is loaded high.
    let pointer = |s: &trace::Store| s.n as usize == env.arch.ptr_size() && matches!(s.data, Data::Val(Val::Const(c)) if env.offset(c).is_some());
    let useful = |s: &trace::Store| matches!(s.data, Data::Bytes(_) | Data::Val(Val::Const(_) | Val::Slot(_))) && (env.image.is_none() || !pointer(s));
    if stores.iter().filter(|s| useful(s)).map(|s| s.n as usize).sum::<usize>() < 5 {
        return vec![];
    }
    let mut cells: Vec<(i64, u32, Option<u8>)> = vec![];
    let resolved: Vec<trace::Store> = stores.iter().take(512).map(|s| s.resolve(env)).collect();
    for (i, s) in resolved.iter().enumerate() {
        let skip = env.image.is_some() && pointer(s);
        for j in 0..s.n as usize {
            cells.push((s.addr + j as i64, i as u32, if skip { None } else { s.byte(j) }));
        }
    }
    // Later stores win.
    cells.sort_by_key(|c| (c.0, std::cmp::Reverse(c.1)));
    cells.dedup_by_key(|c| c.0);
    let mut out = vec![];
    let mut i = 0;
    while i < cells.len() {
        let mut n = 1;
        while i + n < cells.len() && cells[i + n].0 == cells[i].0 + n as i64 && cells[i + n].2.is_some() && cells[i].2.is_some() {
            n += 1;
        }
        let run = &cells[i..i + n];
        i += n;
        if n < 5 {
            continue;
        }
        let bytes: Vec<u8> = run.iter().filter_map(|c| c.2).collect();
        let ok = |c: u8| (0x20..0x7F).contains(&c) || matches!(c, b'\n' | b'\r' | b'\t');
        let mut p = 0;
        while p < bytes.len() {
            let narrow = bytes[p..].iter().take_while(|c| ok(**c)).count();
            let wide = bytes[p..].chunks_exact(2).take_while(|c| c[1] == 0 && ok(c[0])).count();
            let (len, step) = if wide > narrow { (wide, 2) } else { (narrow, 1) };
            if len < 2 {
                p += 1;
                continue;
            }
            let end = p + len * step;
            let text: String = bytes[p..end].iter().step_by(step).map(|&c| c as char).collect();
            let used = &run[p..end];
            p = end;
            let mut from: Vec<u32> = used.iter().map(|c| c.1).collect();
            from.sort_unstable();
            from.dedup();
            // What follows must end the string, unless the buffer simply stops here.
            let closed = bytes.get(end).is_none_or(|c| *c == 0);
            let more = i < cells.len() && end == bytes.len() && cells[i].0 == run[n - 1].0 + 1;
            let mut kinds: Vec<char> = text.chars().collect();
            kinds.sort_unstable();
            kinds.dedup();
            let words = text.chars().filter(|c| c.is_ascii_alphanumeric()).count();
            // Short text followed by a value is as likely a tag in a structure.
            let min = if step == 2 { 4 } else { 5 } + more as usize;
            if len < min || !closed || kinds.len() < 3 || words * 10 < len * 6 || (from.len() < 2 && len * step < 8) {
                continue;
            }
            // A plain copy of a literal is already readable where it is stored.
            if used.iter().all(|c| matches!(stores[c.1 as usize].data, Data::Val(Val::Slot(_)))) {
                continue;
            }
            let steps = || from.iter().map(|s| resolved[*s as usize].step);
            out.push(StackString {
                xored: from.iter().any(|s| resolved[*s as usize].xored),
                first: steps().min().unwrap_or(0),
                last: steps().max().unwrap_or(0),
                stores: from.len(),
                confidence: if len >= 8 { 0.95 } else if len >= 6 { 0.88 } else { 0.78 },
                wide: step == 2,
                more,
                text,
            });
        }
    }
    out
}

#[cfg(test)]
#[path = "code/tests.rs"]
mod tests;
