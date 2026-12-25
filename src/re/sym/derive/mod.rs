//! Names and types worked out from the code: thunks, RTTI, runtime tables, API use, API hashes.
//!
//! `code` decodes everything once and hands the findings to one small detector per file.
//! A wrong name is worse than none, so each detector asks for proof, and the surer ones
//! go first: an address keeps the first name it gets.
use super::*;
use crate::re::image::{SymbolKind, relocations};
use code::{Api, Ctx, Seen};
use std::collections::{HashMap, HashSet};
use view::{Headers, Names, View};

pub mod api;
mod calls;
mod code;
mod golang;
mod hash;
mod itanium;
mod known;
pub mod live_rtti;
mod rtti;
mod rust;
mod tables;
mod thunks;
mod undname;
mod view;

pub use view::ordinal;

/// Raw bytes are searched for shellcode only up to this size.
const MAX_RAW: u64 = 32 << 20;

pub fn find(code: &Code) -> Found {
    match code.image {
        Some(_) => View::new(code).map(|v| image(code, &v)).unwrap_or_default(),
        None if code.snap.len() <= MAX_RAW => raw(code),
        None => Found::default(),
    }
}

/// Where functions of a PE start for certain, by address: what the file or its debug information says
/// itself. A byte put there while the program runs must not be the middle of an instruction or data,
/// so a name alone is not enough: libraries export tables and constants from among their code too.
pub fn starts(code: &Code) -> Vec<u64> {
    let Some(view) = View::new(code).filter(|v| v.pe) else { return vec![] };
    let headers = Headers::read(&view);
    let mut all: Vec<u64> = headers.spans.iter().filter(|s| !s.piece).map(|s| s.start).collect();
    all.extend(headers.targets.iter().chain(&headers.tls_callbacks));
    if let Some(i) = view.image {
        all.extend(i.entry);
        // Debug information names other things among the code as well, but only functions with parameters.
        let function = |s: &&Symbol| match s.kind {
            SymbolKind::Export => !s.name.starts_with('?') || debug::parts(&s.name).is_some_and(|p| p.detail.ends_with(')')),
            _ => s.source == Source::Debug && s.detail.ends_with(')'),
        };
        all.extend(i.symbols.iter().filter(function).map(|s| s.va));
    }
    if headers.spans.is_empty() {
        all.extend(rtti::find(&view, code.token).tables.iter().flat_map(|t| &t.functions));
    }
    // What the loader adds the slide to is an address, and none begins an instruction.
    let read = |rva: u64, out: &mut [u8]| {
        let b = view.tail(view.base.wrapping_add(rva)).unwrap_or_default();
        let n = b.len().min(out.len());
        out[..n].copy_from_slice(&b[..n]);
        n
    };
    let mut fields = relocations(&read);
    fields.sort_unstable();
    let address = |va: u64| {
        let rva = va.wrapping_sub(view.base);
        fields[..fields.partition_point(|f| f.0 as u64 <= rva)].last().is_some_and(|f| rva < f.0 as u64 + f.1 as u64)
    };
    all.retain(|&va| view.is_code(va) && !address(va) && headers.span_at(va).is_none_or(|s| s.start == va && !s.piece));
    all.sort_unstable();
    all.dedup();
    all
}

/// A file without headers, such as shellcode. There are no addresses to name, only remarks.
fn raw(code: &Code) -> Found {
    let arches: &[Arch] = if code.arch == Arch::Arm64 { &[Arch::Arm64] } else { &[Arch::X64, Arch::X86] };
    code.token.set_total(code.snap.len() * arches.len() as u64);
    let mut best: Option<(usize, bool, Found)> = None;
    let mut hashes = Some(hash::Hashes::build());
    for &arch in arches {
        let view = View::raw(code, arch);
        let headers = Headers::default();
        let ctx = Ctx { view: &view, headers: &headers, apis: vec![], known: HashMap::new(), watch: HashSet::new(), vtables: HashSet::new(), hashes: hashes.take().unwrap_or_else(hash::Hashes::build), starts: vec![0] };
        let seen = code::sweep(&ctx, code.token);
        let hashed = ctx.hashes.judge(&seen.hashes, seen.constants.len(), seen.clues);
        let mut found = Found { notes: seen.notes.iter().map(|n| (n.0, n.1.to_string())).collect(), ..Default::default() };
        let (mut names, mut marks) = (Names::new(&view), vec![]);
        calls::report(&ctx, &seen, &hashed, &mut names, &mut marks, &mut found.notes);
        hash_notes(&view, &seen, &hashed, &mut found.notes);
        // Read as the wrong kind of code, constants mostly survive but calls do not.
        let score = (hashed.len() * 4 + found.notes.len(), arch == code.arch);
        if best.as_ref().is_none_or(|b| score > (b.0, b.1)) {
            best = Some((score.0, score.1, found));
        }
        hashes = Some(ctx.hashes);
    }
    let mut found = best.map(|b| b.2).unwrap_or_default();
    tidy(&mut found);
    found
}

fn hash_notes(view: &View, seen: &Seen, hashed: &HashMap<u32, (&'static str, &str)>, notes: &mut Vec<(u64, String)>) {
    for (at, value) in &seen.hashes {
        if let Some((name, how)) = hashed.get(value) {
            notes.extend(view.off(*at).map(|o| (o, format!("{name} ({how})"))));
        }
    }
}

fn image(code: &Code, view: &View) -> Found {
    let token = code.token;
    token.set_total(view.parts.iter().map(|p| if p.exec { p.data.len() as u64 } else { 0 }).sum::<u64>() * 5 / 4);
    let headers = Headers::read(view);
    let (hashes, (mut rtti, (go, locations))) = rayon::join(hash::Hashes::build, || rayon::join(|| rtti::find(view, token), || rayon::join(|| golang::find(view, token), || rust::find(view, token))));

    let mut apis: Vec<Api> = vec![];
    let mut known = HashMap::new();
    let image = view.image.map(|i| i.symbols.as_slice()).unwrap_or_default();
    for s in image.iter().chain(&headers.delayed).filter(|s| s.va != 0) {
        // The system's own libraries call the functions they export.
        if s.kind == SymbolKind::Import || api::sig(&s.name).is_some_and(|_| view.is_code(s.va)) {
            let name = match s.name.strip_prefix("ORDINAL ").and_then(|n| n.parse().ok()) {
                Some(n) => view::ordinal(&s.detail, n),
                None => s.name.clone(),
            };
            known.insert(s.va, apis.len() as u32);
            apis.push(Api { sig: api::sig(&name), name });
        }
    }

    let mut starts: Vec<u64> = headers.spans.iter().map(|s| s.start).collect();
    starts.extend(image.iter().map(|s| s.va).chain(headers.targets.iter().copied()).chain(headers.tls_callbacks.iter().copied()).filter(|&v| view.is_code(v)));
    starts.extend(go.functions.iter().map(|f| f.0).chain(rtti.tables.iter().flat_map(|t| t.functions.iter().copied())));
    starts.extend(view.image.and_then(|i| i.entry).filter(|&e| view.is_code(e)));
    starts.sort_unstable();
    starts.dedup();

    let ctx = Ctx { view, headers: &headers, apis, known, watch: locations.iter().map(|l| l.va).collect(), vtables: rtti.tables.iter().map(|t| t.va).collect(), hashes, starts };
    let seen = code::sweep(&ctx, token);
    let mut found = Found::default();
    if token.cancelled() {
        return found;
    }
    rtti.trim(&seen, view.ptr);
    let starts = functions(&ctx, &seen);

    let mut names = Names::new(view);
    let (marks, notes) = (&mut found.marks, &mut found.notes);
    headers.delayed.iter().cloned().for_each(|s| names.push(s));
    known::headers(&ctx, &mut names);
    go.name(&mut names);
    rtti.name(&ctx, &mut names, marks);
    let elf = view.image.filter(|_| !view.pe);
    thunks::stubs(&ctx, &starts.all, |slot| ctx.known.get(&slot).map(|&a| ctx.apis[a as usize].name.clone()).or_else(|| elf?.name_at(slot).map(|n| format!("{n}@plt"))), &mut names);
    known::main(&ctx, &starts.all, &mut names);
    known::library(&ctx, &starts.all, &mut names);
    let hashed = ctx.hashes.judge(&seen.hashes, seen.constants.len(), seen.clues);
    calls::report(&ctx, &seen, &hashed, &mut names, marks, notes);
    rtti.methods(view, &seen, &mut names);
    tables::vtables(&ctx, &seen, &starts.all, &mut names, marks);
    tables::report(&ctx, &seen, &mut names, marks, notes);
    known::said_names(&ctx, &seen, &mut names);
    rust::report(view, &locations, &seen.watched, |va| starts.containing(va), &mut names, notes);
    thunks::forwards(&ctx, &starts.all, &mut names);
    // Those with calls come before the same address without.
    for (va, calls) in &starts.unnamed {
        if view.image.is_none_or(|i| i.name_at(*va).is_none()) {
            let why = match calls {
                0 => "Nothing calls it directly".into(),
                1 => "Called from one place".into(),
                n => format!("Called from {n} places"),
            };
            names.add(*va, format!("sub_{va:X}"), why);
        }
    }
    notes.extend(seen.notes.iter().filter_map(|n| Some((view.off(n.0)?, n.1.to_string()))));
    hash_notes(view, &seen, &hashed, notes);

    found.symbols = names.list;
    for s in found.symbols.iter_mut().filter(|s| s.size == 0) {
        s.size = headers.span_at(s.va).filter(|x| x.start == s.va).map_or(0, |x| (x.end - x.start) as u32);
    }
    found.symbols.sort_by_key(|s| s.va);
    tidy(&mut found);
    found
}

/// One remark per place, the first one said about it.
fn tidy(found: &mut Found) {
    found.notes.sort_by_key(|n| n.0);
    found.notes.dedup_by(|b, a| {
        let same = a.0 == b.0;
        if same && a.1 != b.1 && a.1.len() + b.1.len() < 200 && !a.1.contains(&b.1) {
            a.1 = format!("{}; {}", a.1, b.1);
        }
        same
    });
}

/// Where functions start.
struct Starts {
    /// Sorted.
    all: Vec<u64>,
    /// Those only calls tell of, and how many calls there are.
    unnamed: Vec<(u64, u32)>,
}

impl Starts {
    fn containing(&self, va: u64) -> Option<u64> {
        self.all.get(self.all.partition_point(|&s| s <= va).checked_sub(1)?).copied()
    }
}

/// Add the targets of calls to the starts known beforehand. Bytes that are not code decode
/// to calls as well, so a target must look the part.
fn functions(ctx: &Ctx, seen: &Seen) -> Starts {
    let view = ctx.view;
    let mut all: Vec<u64> = ctx.starts.iter().copied().filter(|&s| ctx.headers.span_at(s).is_none_or(|x| x.start == s && !x.piece)).collect();
    let mut unnamed = vec![];
    let opens = |va: u64| {
        let b = view.tail(va).unwrap_or_default();
        match view.arch {
            // push ebp, mov edi edi, push reg, sub esp, endbr
            Arch::X86 => [&[0x55, 0x8B, 0xEC][..], &[0x55, 0x89, 0xE5], &[0x8B, 0xFF], &[0x83, 0xEC], &[0x81, 0xEC], &[0xF3, 0x0F, 0x1E], &[0x6A], &[0x51], &[0x53], &[0x56], &[0x57]].iter().any(|p| b.starts_with(p)),
            _ => true,
        }
    };
    for group in seen.called.chunk_by(|a, b| a == b) {
        let va = group[0];
        if !view.is_code(va) || ctx.headers.span_at(va).is_some_and(|s| s.start != va) || (view.arch == Arch::Arm64 && va % 4 != 0) {
            continue;
        }
        // After a return, padding or another jump.
        let before = view.bytes(va.wrapping_sub(1), 1).map_or(0xCC, |b| b[0]);
        let fresh = view.arch == Arch::Arm64 || matches!(before, 0xCC | 0x90 | 0xC3 | 0x00) || view.bytes(va.wrapping_sub(3), 1).is_some_and(|b| b[0] == 0xC2) || va % 16 == 0;
        // Hardly anything else begins on a multiple of 16 behind an `int3`.
        let opens = opens(va) || before == 0xCC && va % 16 == 0;
        if (opens && fresh) || (group.len() > 1 && (opens || fresh)) {
            all.push(va);
            unnamed.push((va, group.len() as u32));
            let to = thunks::settle(view, va);
            if to != va && ctx.headers.span_at(to).is_none_or(|s| s.start == to) {
                all.push(to);
                unnamed.push((to, group.len() as u32));
            }
        }
    }
    // Functions nothing calls directly, set off by padding.
    if view.arch == Arch::X86 {
        let lone = seen.functions.iter().map(|f| f.start).filter(|&f| f % 16 == 0 && opens(f) && view.bytes(f.wrapping_sub(1), 1).is_some_and(|b| b[0] == 0xCC));
        let lone: Vec<u64> = lone.collect();
        unnamed.extend(lone.iter().map(|&f| (f, 0)));
        all.extend(lone);
    }
    unnamed.extend(ctx.headers.targets.iter().map(|&t| (t, 0)));
    all.sort_unstable();
    all.dedup();
    Starts { all, unnamed }
}
