//! One pass over the code that feeds every detector.
//!
//! Values are followed from instruction to instruction only where the outcome is certain:
//! within a run of code nothing jumps into, forgetting a register as soon as something
//! else may have written it. The one exception is a preserved register written once in a
//! whole function, which is how compilers keep `this` or an import's address at hand.
use super::{
    api::{self, Sig},
    hash::Hashes,
    tables::Table,
    thunks,
    view::{Headers, Span, View},
};
use crate::core::jobs::Token;
use crate::re::image::Arch;
use rayon::prelude::*;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
};

mod arm64;
mod x86;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Val {
    #[default]
    Unknown,
    /// A number or an address.
    Const(u64),
    /// What the global at this address holds.
    Load(u64),
    /// The function's own argument.
    Arg(u8),
    /// Address of a stack slot.
    Stack(i32),
    /// Result of an API, and its most telling argument: a name where it takes one, else the first.
    Ret(u32, u64),
    /// Thread and process environment blocks, and the loader data that hangs off them.
    Teb,
    Peb,
    Ldr,
}

/// A value, and the address of the earliest instruction it rests on.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct V {
    pub val: Val,
    pub since: u64,
}

impl V {
    pub fn constant(self) -> Option<u64> {
        if let Val::Const(c) = self.val { Some(c) } else { None }
    }
}

pub struct Api {
    pub name: String,
    pub sig: Option<&'static Sig>,
}

/// Everything the pass needs to know beforehand.
pub struct Ctx<'a> {
    pub view: &'a View<'a>,
    pub headers: &'a Headers,
    pub apis: Vec<Api>,
    /// Import slots, and functions that are themselves known APIs.
    pub known: HashMap<u64, u32>,
    /// Data worth reporting when code refers to it.
    pub watch: HashSet<u64>,
    pub vtables: HashSet<u64>,
    pub hashes: Hashes,
    /// Places where an instruction certainly starts, sorted.
    pub starts: Vec<u64>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Arg {
    Unknown,
    Const(u64),
    /// Text built on the stack.
    Text(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Callee {
    Api(u32),
    /// Found by its hash.
    Hashed(&'static str),
}

/// A call of a known function with at least one known argument.
#[derive(Clone, Debug)]
pub struct Site {
    pub at: u64,
    pub callee: Callee,
    pub args: Vec<(Arg, u64)>,
}

/// An API's result put into a global.
#[derive(Clone, Copy, Debug)]
pub struct Store {
    pub at: u64,
    pub since: u64,
    pub to: u64,
    pub api: u32,
    pub arg: u64,
}

/// The address of a table of code pointers stored into some object.
#[derive(Clone, Copy, Debug)]
pub struct Object {
    pub at: u64,
    pub since: u64,
    pub table: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Function {
    pub start: u64,
    pub end: u64,
    /// The start is certain rather than guessed from padding.
    pub sure: bool,
    /// First and last vtable stored at the start of the object in the first argument.
    pub vtable: Option<(u64, u64)>,
    /// Every way out returns the first argument.
    pub returns_this: bool,
    pub tests_flag: bool,
}

/// Text passed to `callee` that looks like the name of the function passing it.
#[derive(Clone, Copy, Debug)]
pub struct Named {
    pub function: u64,
    pub callee: u64,
    pub arg: u8,
    pub text: u64,
}

/// Any call, for closer looks at single functions.
#[derive(Clone, Copy, Debug)]
pub struct Call {
    pub to: Option<u64>,
    pub api: Option<u32>,
    pub args: [V; 4],
}

#[derive(Default)]
pub struct Seen {
    pub functions: Vec<Function>,
    /// Targets of direct calls, one entry per call.
    pub called: Vec<u64>,
    pub sites: Vec<Site>,
    pub stores: Vec<Store>,
    pub objects: Vec<Object>,
    /// Constants that some API name hashes to.
    pub hashes: Vec<(u64, u32)>,
    pub constants: Vec<u32>,
    pub clues: u32,
    pub watched: Vec<(u64, u64)>,
    pub tables: Vec<Table>,
    pub named: Vec<Named>,
    pub notes: Vec<(u64, &'static str)>,
    /// Targets of jumps that leave their batch.
    pub far: Vec<u64>,
    pub calls: Vec<Call>,
}

impl Seen {
    fn append(&mut self, mut o: Seen) {
        self.functions.append(&mut o.functions);
        self.called.append(&mut o.called);
        self.sites.append(&mut o.sites);
        self.stores.append(&mut o.stores);
        self.objects.append(&mut o.objects);
        self.hashes.append(&mut o.hashes);
        self.constants.append(&mut o.constants);
        self.clues |= o.clues;
        self.watched.append(&mut o.watched);
        self.tables.append(&mut o.tables);
        self.named.append(&mut o.named);
        self.notes.append(&mut o.notes);
        self.far.append(&mut o.far);
    }

    /// Drop what rests on values that a jump from elsewhere may have bypassed.
    fn settle(&mut self) {
        self.far.par_sort_unstable();
        self.far.dedup();
        let far = std::mem::take(&mut self.far);
        let clean = |since: u64, at: u64| {
            let i = far.partition_point(|&t| t <= since);
            far.get(i).is_none_or(|&t| t > at)
        };
        for s in &mut self.sites {
            for a in s.args.iter_mut().filter(|a| !clean(a.1, s.at)) {
                a.0 = Arg::Unknown;
            }
        }
        self.stores.retain(|s| clean(s.since, s.at));
        self.objects.retain(|o| clean(o.since, o.at));
        self.constants.par_sort_unstable();
        self.constants.dedup();
        self.called.par_sort_unstable();
    }
}

const BATCH: u64 = 128 << 10;

/// Decode all code once.
pub fn sweep(ctx: &Ctx, token: &Token) -> Seen {
    let mut batches: Vec<Range<u64>> = vec![];
    for p in ctx.view.parts.iter().filter(|p| p.exec) {
        let mut at = p.va;
        while at < p.file_end() {
            let to = cut(ctx, at + BATCH, p.file_end());
            batches.push(at..to);
            at = to;
        }
    }
    let parts: Vec<Seen> = batches
        .into_par_iter()
        .map(|r| {
            let mut out = Seen::default();
            if !token.cancelled() {
                let n = r.end - r.start;
                batch(ctx, r, &mut out, false);
                token.advance(n);
            }
            out
        })
        .collect();
    let mut all = Seen::default();
    parts.into_iter().for_each(|p| all.append(p));
    all.settle();
    all
}

/// Look at one function again, keeping every call.
pub fn trace(ctx: &Ctx, range: Range<u64>) -> Vec<Call> {
    let mut out = Seen::default();
    if range.end > range.start && range.end - range.start < 1 << 16 {
        batch(ctx, range, &mut out, true);
    }
    out.calls
}

/// A good place to split at or after `at`: a known start, else the end of some padding.
fn cut(ctx: &Ctx, at: u64, end: u64) -> u64 {
    if at >= end {
        return end;
    }
    let i = ctx.starts.partition_point(|&s| s < at);
    if let Some(&s) = ctx.starts.get(i).filter(|&&s| s < at + BATCH) {
        return s.min(end);
    }
    let b = ctx.view.tail(at).unwrap_or_default();
    let b = &b[..b.len().min(BATCH as usize)];
    let pad = |k: usize| matches!(b[k], 0xCC | 0x90);
    let found = (2..b.len()).find(|&k| (at + k as u64) % 16 == 0 && pad(k - 1) && pad(k - 2) && !pad(k));
    if ctx.view.arch == Arch::Arm64 { at.next_multiple_of(4).min(end) } else { found.map_or(at, |k| at + k as u64).min(end) }
}

fn batch(ctx: &Ctx, range: Range<u64>, out: &mut Seen, calls: bool) {
    let Some(b) = ctx.view.tail(range.start) else { return };
    let b = &b[..b.len().min((range.end - range.start) as usize)];
    match ctx.view.arch {
        Arch::X86 | Arch::X64 => x86::batch(ctx, range, b, out, calls),
        Arch::Arm64 => arm64::batch(ctx, range, b, out, calls),
        _ => {}
    }
}

/// Registers, stack and findings while walking through a function.
struct Machine<'a, 'c> {
    ctx: &'c Ctx<'a>,
    out: &'c mut Seen,
    keep_calls: bool,
    regs: [V; 32],
    /// Values of preserved registers that are written once in the function.
    fixed: [Option<V>; 32],
    /// Offset from the stack pointer at the start of the function, size, value.
    slots: Vec<(i32, u8, V)>,
    sp: i32,
    f: Function,
    returns: u32,
    /// Address of the instruction being looked at.
    at: u64,
}

const MAX_SLOTS: usize = 64;

impl<'a, 'c> Machine<'a, 'c> {
    fn new(ctx: &'c Ctx<'a>, out: &'c mut Seen, keep_calls: bool) -> Self {
        Self { ctx, out, keep_calls, regs: Default::default(), fixed: [None; 32], slots: vec![], sp: 0, f: Function::default(), returns: 0, at: 0 }
    }

    fn begin(&mut self, start: u64, end: u64, sure: bool, whole: bool, args: &[usize]) {
        self.f = Function { start, end, sure, ..Default::default() };
        self.returns = 0;
        self.fixed = [None; 32];
        self.at = start;
        self.forget();
        if whole {
            for (i, &r) in args.iter().enumerate() {
                self.regs[r] = V { val: Val::Arg(i as u8), since: start };
            }
        }
    }

    fn finish(&mut self) {
        if self.f.end > self.f.start {
            self.f.returns_this &= self.returns > 0;
            self.out.functions.push(self.f);
        }
    }

    /// Something may jump here with other values.
    fn forget(&mut self) {
        for (r, f) in self.regs.iter_mut().zip(&self.fixed) {
            *r = f.unwrap_or_default();
        }
        self.slots.clear();
        self.sp = 0;
    }

    fn v(&self, val: Val) -> V {
        V { val, since: self.at }
    }

    fn slot(&self, off: i32) -> V {
        self.slots.iter().rev().find(|s| s.0 == off).map_or(V::default(), |s| s.2)
    }

    fn put(&mut self, off: i32, size: u8, v: V) {
        self.slots.retain(|s| s.0.saturating_add(s.1 as i32) <= off || s.0 >= off.saturating_add(size as i32));
        if self.slots.len() < MAX_SLOTS && v.val != Val::Unknown {
            self.slots.push((off, size, v));
        }
    }

    /// Text assembled in stack slots from `off` on.
    fn stack_text(&self, off: i32, wide: bool) -> Option<String> {
        let mut raw = vec![];
        let mut at = off;
        while let Some((_, size, v)) = self.slots.iter().rev().find(|s| s.0 == at)
            && let Some(c) = v.constant()
            && raw.len() < 256
        {
            raw.extend_from_slice(&c.to_le_bytes()[..*size as usize]);
            at = at.wrapping_add(*size as i32);
        }
        let text: String = if wide { raw.chunks_exact(2).map(|c| if c[1] == 0 { c[0] } else { 0 }).take_while(|&c| c != 0).map(char::from).collect() } else { raw.iter().take_while(|&&c| c != 0).map(|&c| c as char).collect() };
        (text.len() > 1 && text.bytes().all(|c| (0x20..0x7F).contains(&c))).then_some(text)
    }

    /// The API behind a direct call target or a pointer slot.
    fn api(&self, to: u64) -> Option<u32> {
        if let Some(&a) = self.ctx.known.get(&to) {
            return Some(a);
        }
        let slot = thunks::slot(self.ctx.view, to)?;
        self.ctx.known.get(&slot).copied()
    }

    fn load(&mut self, addr: u64) -> V {
        self.v(Val::Load(addr))
    }

    fn refers(&mut self, to: u64) {
        if self.ctx.watch.contains(&to) {
            self.out.watched.push((self.at, to));
        }
    }

    fn constant(&mut self, c: u32) {
        if c > 0xFFFF && c < 0xFFFF_0000 {
            self.out.constants.push(c);
            if self.ctx.hashes.maybe(c) {
                self.out.hashes.push((self.at, c));
            }
        }
    }

    /// `v` goes to `base + disp`, which is `addr` if that is known.
    fn stored(&mut self, addr: Option<u64>, base: V, disp: i64, v: V) {
        match (addr, v.val) {
            (Some(to), Val::Ret(api, arg)) if self.ctx.view.is_data(to) => self.out.stores.push(Store { at: self.at, since: v.since, to, api, arg }),
            (_, Val::Const(t)) if t % self.ctx.view.ptr as u64 == 0 && self.ctx.view.is_constant(t) => {
                if self.ctx.vtables.contains(&t) && base.val == Val::Arg(0) && disp == 0 {
                    self.f.vtable = Some((self.f.vtable.map_or(t, |x| x.0), t));
                }
                if self.ctx.view.word(t).is_some_and(|f| self.ctx.view.is_code(f)) {
                    self.out.objects.push(Object { at: self.at, since: v.since, table: t });
                }
            }
            _ => {}
        }
    }

    fn returned(&mut self, v: V) {
        self.f.returns_this = v.val == Val::Arg(0) && (self.returns == 0 || self.f.returns_this);
        self.returns += 1;
    }

    /// A call or, when `tail`, a jump to another function. Returns the API and its result.
    fn call(&mut self, to: Option<u64>, api: Option<u32>, tail: bool, arg: impl Fn(&Self, usize) -> V) -> V {
        if let Some(to) = to.filter(|_| !tail) {
            self.out.called.push(to);
        }
        if self.keep_calls {
            self.out.calls.push(Call { to, api, args: std::array::from_fn(|i| arg(self, i)) });
        }
        if let Some(callee) = to.or(api.map(|a| a as u64)) {
            for i in 0..5 {
                if let Val::Const(text) = arg(self, i).val
                    && self.ctx.view.is_constant(text)
                    && super::known::own_name(self.ctx.view, text).is_some()
                {
                    self.out.named.push(Named { function: self.f.start, callee, arg: i as u8, text });
                }
            }
        }
        let Some(a) = api else { return V::default() };
        let known = &self.ctx.apis[a as usize];
        if let Some(sig) = known.sig {
            self.site(Callee::Api(a), sig, |m, i| arg(m, i));
        }
        match known.name.as_str() {
            // These hand back what they are given, scrambled.
            "EncodePointer" | "RtlEncodePointer" | "DecodePointer" | "RtlDecodePointer" => arg(self, 0),
            name => {
                let named = known.sig.and_then(|s| s.params.iter().position(|p| matches!(p, api::Param::Text(_, kind) if !kind.is_empty())));
                let telling = arg(self, if name == "GetProcAddress" { 1 } else { named.unwrap_or(0) });
                self.result(a, telling)
            }
        }
    }

    fn result(&self, api: u32, arg: V) -> V {
        match arg.constant() {
            Some(c) => V { val: Val::Ret(api, c), since: arg.since.min(self.at) },
            None => self.v(Val::Ret(api, 0)),
        }
    }

    /// `arg` takes the number of a parameter.
    fn site(&mut self, callee: Callee, sig: &Sig, arg: impl Fn(&Self, usize) -> V) {
        let mut some = false;
        let args = sig.params.iter().enumerate().map(|(i, p)| {
            let v = arg(self, i);
            let a = match (v.val, p) {
                (Val::Const(c), _) => Arg::Const(c),
                (Val::Stack(o), api::Param::Text(wide, _)) => self.stack_text(o, *wide).map_or(Arg::Unknown, Arg::Text),
                _ => Arg::Unknown,
            };
            some |= a != Arg::Unknown && *p != api::Param::Any;
            (a, v.since)
        });
        let args = args.collect();
        if some {
            self.out.sites.push(Site { at: self.at, callee, args });
        }
    }
}

/// Where functions start among instructions at `ips`, as index and whether that is certain.
/// `ends` tells whether control never passes from an instruction to the next, `pads` whether
/// it only fills space.
fn split(ctx: &Ctx, range: &Range<u64>, ips: &[u64], called: &[u64], ends: impl Fn(usize) -> bool, pads: impl Fn(usize) -> bool) -> Vec<(usize, bool)> {
    let spans = &ctx.headers.spans;
    let mut span = spans.partition_point(|s| s.end <= range.start);
    let mut start = ctx.starts.partition_point(|&s| s < range.start);
    let mut out = vec![];
    // Whether the code before this ended for certain, and whether padding followed.
    let (mut ended, mut padded) = (true, true);
    for (i, &ip) in ips.iter().enumerate() {
        while spans.get(span).is_some_and(|s| s.end <= ip) {
            span += 1;
        }
        while ctx.starts.get(start).is_some_and(|&s| s < ip) {
            start += 1;
        }
        if pads(i) {
            padded = true;
            continue;
        }
        let inside = spans.get(span).filter(|s| s.start <= ip);
        let sure = match inside {
            Some(s) => s.start == ip,
            None => ctx.starts.get(start) == Some(&ip) || (ended && called.binary_search(&ip).is_ok()),
        };
        let guess = inside.is_none() && ended && padded && ip % 16 == 0;
        if sure || guess || i == 0 {
            out.push((i, sure));
        }
        (ended, padded) = (ends(i), false);
    }
    out
}

fn span_starting(headers: &Headers, va: u64) -> Option<&Span> {
    headers.spans.binary_search_by_key(&va, |s| s.start).ok().map(|i| &headers.spans[i])
}
