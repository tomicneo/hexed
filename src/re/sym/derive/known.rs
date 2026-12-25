//! Functions and data that every program built with the same tools has, and functions that
//! say their own name.
use super::{
    api::Param,
    code::{self, Call, Ctx, Seen, V, Val},
    thunks,
    view::{Names, View},
};
use crate::re::image::Arch;
use std::collections::{HashMap, HashSet};

/// Names the headers give outright.
pub fn headers(ctx: &Ctx, names: &mut Names) {
    for &(va, name, why) in &ctx.headers.names {
        names.add(va, name, why);
    }
    for (i, &va) in ctx.headers.tls_callbacks.iter().enumerate() {
        names.add(va, format!("tls_callback_{i}"), "TLS directory: runs before the entry point and when threads start or end");
    }
    // What the control flow guard pointers point to until the loader changes them.
    for &(slot, name, _) in &ctx.headers.names {
        let stub = match name {
            "__guard_check_icall_fptr" => "_guard_check_icall_nop",
            "__guard_dispatch_icall_fptr" => "_guard_dispatch_icall_nop",
            _ => continue,
        };
        if let Some(f) = ctx.view.word(slot).filter(|&f| ctx.view.is_code(f)) {
            names.add(f, stub, format!("{name} points here"));
        }
    }
}

/// Opening bytes of runtime functions, `..` for any. Taken from Visual C++ libraries of
/// several versions, and long enough to occur in nothing else.
const OPENINGS: &str = include_str!("openings.txt");

struct Opening {
    name: &'static str,
    bytes: Vec<Option<u8>>,
}

fn openings(arch: Arch) -> Vec<Opening> {
    let want = arch.label();
    OPENINGS
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let mut w = l.split(' ');
            let (a, name, hex) = (w.next()?, w.next()?, w.next()?);
            (a == want).then(|| Opening { name, bytes: (0..hex.len() / 2).map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect() })
        })
        .collect()
}

/// Compare every function start with the known openings.
pub fn library(ctx: &Ctx, starts: &[u64], names: &mut Names) {
    let list = openings(ctx.view.arch);
    let mut by: HashMap<u8, Vec<&Opening>> = HashMap::new();
    for o in &list {
        by.entry(o.bytes.first().copied().flatten().unwrap_or(0)).or_default().push(o);
    }
    let cookie = ctx.headers.cookie;
    let mut hits: HashMap<&str, Vec<u64>> = HashMap::new();
    for &va in starts {
        let Some(b) = ctx.view.tail(va) else { continue };
        for o in by.get(&b[0]).into_iter().flatten() {
            if b.len() >= o.bytes.len() && o.bytes.iter().zip(b).all(|(p, b)| p.is_none_or(|p| p == *b)) {
                hits.entry(o.name).or_default().push(va);
            }
        }
        let checks = cookie.is_some_and(|c| match ctx.view.arch {
            // cmp rcx, [cookie] / jne
            Arch::X64 => b.starts_with(&[0x48, 0x3B, 0x0D]) && ctx.view.u32(va + 3).map(|d| (va + 7).wrapping_add(d as i32 as u64)) == Some(c) && matches!(b.get(7), Some(0x75 | 0x0F | 0xF2)),
            Arch::X86 => b.starts_with(&[0x3B, 0x0D]) && ctx.view.u32(va + 2) == Some(c as u32) && matches!(b.get(6), Some(0x75 | 0x0F | 0xF2)),
            _ => false,
        });
        if checks {
            names.add(va, "__security_check_cookie", "Compares its argument with the security cookie");
        }
    }
    for (name, list) in hits {
        // Two functions with one opening means it is not as particular as believed.
        if let [va] = list[..] {
            names.add(va, name, "Starts with the same bytes as the runtime library's");
        }
    }
}

/// The C runtime's start-up code, and through it `main`.
pub fn main(ctx: &Ctx, starts: &[u64], names: &mut Names) {
    let Some(entry) = ctx.view.image.and_then(|i| i.entry) else { return };
    if !ctx.view.pe || !ctx.view.is_code(entry) {
        return;
    }
    let end = |va: u64| ctx.headers.span_at(va).map_or_else(|| starts.get(starts.partition_point(|&s| s <= va)).copied().unwrap_or(va + 0x400).min(va + 0x1000), |s| s.end);
    let trace = |va: u64| code::trace(ctx, va..end(va));
    let settle = |va: u64| thunks::settle(ctx.view, va);
    let local = |calls: &[Call]| -> Vec<u64> { calls.iter().filter(|c| c.api.is_none()).filter_map(|c| c.to).filter(|&t| ctx.view.is_code(t)).map(settle).collect() };
    let first = trace(settle(entry));
    // `entry` sets up the cookie, then goes on in one other function.
    let next = local(&first);
    if let [init, common] = next[..] {
        if touches_cookie(ctx, init) {
            names.add(init, "__security_init_cookie", "First call of the entry point; sets the security cookie");
        }
        if let Some((va, name, why)) = find_main(ctx, &trace(common)) {
            names.add(settle(va), name, why);
            names.add(common, "__scrt_common_main_seh", "Second call of the entry point; runs main");
            return;
        }
    }
    // Unoptimised code goes through a few more functions.
    let (mut seen, mut layer) = (HashSet::from([entry]), vec![first]);
    for _ in 0..4 {
        if let Some((va, name, why)) = layer.iter().find_map(|c| find_main(ctx, c)) {
            names.add(settle(va), name, why);
            return;
        }
        layer = layer.iter().flat_map(|c| local(c)).filter(|&f| seen.insert(f)).take(64).map(trace).collect();
    }
}

/// Whether the function's first instructions refer to the security cookie.
fn touches_cookie(ctx: &Ctx, va: u64) -> bool {
    let (Some(c), Some(b)) = (ctx.headers.cookie, ctx.view.tail(va)) else { return false };
    let b = &b[..b.len().min(64)];
    (0..b.len().saturating_sub(4)).any(|k| {
        let d = u32::from_le_bytes(b[k..k + 4].try_into().unwrap());
        if ctx.view.ptr == 8 { (va + k as u64 + 4).wrapping_add(d as i32 as u64) == c } else { d as u64 == c }
    })
}

/// The call whose arguments can only be those of `main` or `WinMain`.
fn find_main(ctx: &Ctx, calls: &[Call]) -> Option<(u64, &'static str, &'static str)> {
    let api = |c: &Call| c.api.map(|a| ctx.apis[a as usize].name.as_str());
    let wide = calls.iter().filter_map(api).any(|n| matches!(n, "__wgetmainargs" | "_get_wide_winmain_command_line" | "_initialize_wide_environment" | "_configure_wide_argv" | "__p___wargv" | "GetCommandLineW"));
    let direct = |c: &&Call| c.api.is_none() && c.to.is_some_and(|t| ctx.view.is_code(t));
    // WinMain(image base, 0, command line, how to show)
    if let Some(c) = calls.iter().filter(direct).find(|c| c.args[0].val == Val::Const(ctx.view.base) && c.args[1].val == Val::Const(0)) {
        return Some((c.to?, if wide { "wWinMain" } else { "WinMain" }, "Called by the start-up code with the module's address and 0; its text may be wide"));
    }
    // Universal C runtime: main(*__p___argc(), *__p___argv(), _get_initial_environment()),
    // with the arguments worked out from the last to the first.
    let address = |c: &Call| api(c).map_or_else(|| c.to.is_some_and(|t| gives_address(ctx, t)), |n| matches!(n, "__p___argc" | "__p___argv" | "__p___wargv"));
    let mut found = calls.windows(3).filter(|w| address(&w[0]) && address(&w[1]) && direct(&&w[2]) && !address(&w[2]));
    if let (Some(w), None) = (found.next(), found.next()) {
        return Some((w[2].to?, if wide { "wmain" } else { "main" }, "Called by the start-up code with the program's arguments"));
    }
    // Older runtimes keep all three in globals.
    let global = |v: &V| matches!(v.val, Val::Load(a) if !ctx.known.contains_key(&a) && ctx.view.part(a).is_some_and(|p| p.write));
    let mut found = calls.iter().filter(direct).filter(|c| c.args[..3].iter().all(global) && c.args[0].val != c.args[1].val && c.args[1].val != c.args[2].val);
    match (found.next(), found.next()) {
        (Some(c), None) => Some((c.to?, if wide { "wmain" } else { "main" }, "Called by the start-up code with three globals: argc, argv and the environment")),
        _ => None,
    }
}

/// Whether a function does nothing but return the address of a global.
fn gives_address(ctx: &Ctx, va: u64) -> bool {
    let Some(b) = ctx.view.tail(thunks::settle(ctx.view, va)) else { return false };
    let w = |i: usize| b.get(i * 4..i * 4 + 4).map_or(0, |c| u32::from_le_bytes(c.try_into().unwrap()));
    match ctx.view.arch {
        Arch::X64 => b.starts_with(&[0x48, 0x8D, 0x05]) && b.get(7) == Some(&0xC3),
        Arch::X86 => b[0] == 0xB8 && b.get(5) == Some(&0xC3),
        // adrp / add / ret
        Arch::Arm64 => w(0) & 0x9F00_0000 == 0x9000_0000 && w(1) >> 22 == 0x244 && w(2) == 0xD65F_03C0,
        _ => false,
    }
}

/// Text at `va` if it could be what `__FUNCTION__` gives: a name, perhaps with its class.
pub fn own_name<'a>(view: &'a View, va: u64) -> Option<&'a str> {
    let b = view.tail(va)?;
    let n = b.iter().take(129).take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b':' | b'~')).count();
    if !(5..=128).contains(&n) || b.get(n) != Some(&0) || !(b[0].is_ascii_alphabetic() || b[0] == b'_') {
        return None;
    }
    let s = std::str::from_utf8(&b[..n]).ok()?;
    let scoped = s.split("::").all(|p| !p.is_empty() && !p.contains(':'));
    (scoped && s.bytes().any(|c| c.is_ascii_lowercase())).then_some(s)
}

/// Programs that log with `__FUNCTION__` pass each function's name, always in the same
/// argument of the same callee. Believed only when that pattern holds across the program.
pub fn said_names(ctx: &Ctx, seen: &Seen, names: &mut Names) {
    let mut by: HashMap<(u64, u8), Vec<(u64, u64)>> = HashMap::new();
    for n in &seen.named {
        by.entry((n.callee, n.arg)).or_default().push((n.function, n.text));
    }
    let sure: HashSet<u64> = seen.functions.iter().filter(|f| f.sure).map(|f| f.start).collect();
    let mut found: Vec<(u64, u64)> = vec![];
    for ((callee, arg), uses) in by {
        // Not where an API documents that it takes a string of its own.
        if ctx.apis.get(callee as usize).and_then(|a| a.sig).and_then(|s| s.params.get(arg as usize)).is_some_and(|p| *p != Param::Any) {
            continue;
        }
        let mut pairs = uses.clone();
        pairs.sort_unstable();
        pairs.dedup();
        let functions: HashSet<u64> = pairs.iter().map(|p| p.0).collect();
        let texts: HashSet<&str> = pairs.iter().filter_map(|p| own_name(ctx.view, p.1)).collect();
        let scoped = texts.iter().filter(|t| t.contains("::")).count();
        let one_each = pairs.len() * 10 <= functions.len() * 11 && pairs.len() * 10 <= texts.len() * 11;
        let habit = scoped * 2 > texts.len() || uses.len() * 10 >= functions.len() * 17;
        if texts.len() >= 10 && one_each && habit {
            found.extend(pairs);
        }
    }
    found.sort_unstable();
    found.dedup();
    let mut count: HashMap<&str, usize> = HashMap::new();
    for (_, t) in &found {
        *count.entry(own_name(ctx.view, *t).unwrap_or_default()).or_default() += 1;
    }
    for group in found.chunk_by(|a, b| a.0 == b.0) {
        if let [(f, text)] = group
            && sure.contains(f)
            && let Some(name) = own_name(ctx.view, *text).filter(|n| count[n] == 1)
        {
            names.add(*f, name, "Passes its own name to a logging function");
        }
    }
}
