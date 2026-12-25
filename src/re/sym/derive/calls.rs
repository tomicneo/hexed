//! What calls of Windows functions say: remarks beside them, types and names for globals.
use super::{
    api::{self, Param},
    code::{Arg, Callee, Ctx, Seen},
    tables, thunks,
    view::Names,
};
use crate::re::types::{Mark, Origin, Type};
use std::collections::{BTreeMap, HashMap};

/// Something a global was used for, and the API that shows it. `None` once uses disagree.
type Uses<T> = BTreeMap<u64, Option<(T, String)>>;

fn vote<T: PartialEq>(uses: &mut Uses<T>, va: u64, what: T, api: &str) {
    uses.entry(va).and_modify(|u| if u.as_ref().is_some_and(|u| u.0 != what) { *u = None }).or_insert_with(|| Some((what, api.into())));
}

pub fn report(ctx: &Ctx, seen: &Seen, hashed: &HashMap<u32, (&'static str, &str)>, names: &mut Names, marks: &mut Vec<Mark>, notes: &mut Vec<(u64, String)>) {
    let view = ctx.view;
    let mut typed: Uses<&'static str> = BTreeMap::new();
    let mut roles: Uses<&'static str> = BTreeMap::new();
    for s in &seen.sites {
        let name = match s.callee {
            Callee::Api(a) => ctx.apis[a as usize].name.as_str(),
            // A single match proves nothing; the file as a whole must be hashing names.
            Callee::Hashed(n) if hashed.values().any(|h| h.0 == n) => n,
            Callee::Hashed(_) => continue,
        };
        let Some(sig) = api::sig(name) else { continue };
        for (p, (a, _)) in sig.params.iter().zip(&s.args) {
            let Arg::Const(va) = *a else { continue };
            match p {
                // The length tells an IPv4 address from others.
                Param::To("sockaddr_in") if s.args.get(2).map(|a| &a.0) != Some(&Arg::Const(16)) => {}
                Param::To(ty) if (view.is_data(va) || view.is_constant(va)) && va % 4 == 0 => vote(&mut typed, va, *ty, name),
                Param::Role(role) if view.is_code(va) => vote(&mut roles, thunks::settle(view, va), *role, name),
                _ => {}
            }
        }
        notes.extend(view.off(s.at).zip(remark(ctx, name, &sig.params, &s.args)));
    }
    for (va, u) in typed {
        let Some((ty, api)) = u else { continue };
        let why = format!("passed to {api}");
        // Constants such as interface identifiers are known by their value, not their place.
        if ty != "GUID" {
            names.add(va, format!("{}_{va:X}", ty.to_lowercase()), format!("{ty}, {why}"));
        }
        if let (Some(o), Some(n), Some(part)) = (view.off(va), api::size(ty, view.ptr), view.part(va))
            && va + n as u64 <= part.file_end()
        {
            marks.push(Mark { range: o..o + n as u64, ty: Type::Named(ty.into()), name: names.name(va).unwrap_or_default().into(), origin: Origin::Derived, confidence: 0.95, why });
        }
    }
    for (va, u) in roles {
        if let Some((role, api)) = u {
            names.add(va, format!("{role}_{va:X}"), format!("Passed to {api}"));
        }
    }
    results(ctx, seen, names, marks);
}

/// Globals that hold what an API returned.
fn results(ctx: &Ctx, seen: &Seen, names: &mut Names, marks: &mut Vec<Mark>) {
    let view = ctx.view;
    let mut found: Uses<String> = BTreeMap::new();
    for s in &seen.stores {
        let api = ctx.apis[s.api as usize].name.as_str();
        let text = |wide: bool| if wide { view.wide(s.arg, 260) } else { view.text(s.arg, 260).map(str::to_string) };
        let kind = ctx.apis[s.api as usize].sig.and_then(|g| g.params.iter().find_map(|p| if let Param::Text(w, kind) = p && !kind.is_empty() { Some((*w, *kind)) } else { None }));
        let name = match (api, kind) {
            ("GetProcAddress", _) => text(false).filter(|t| t.bytes().all(|c| c.is_ascii_alphanumeric() || b"_?@$".contains(&c))),
            ("LoadLibraryA" | "LoadLibraryW" | "LoadLibraryExA" | "LoadLibraryExW" | "GetModuleHandleA" | "GetModuleHandleW", _) => text(api.ends_with('W')).map(|t| {
                let file = t.rsplit(['\\', '/']).next().unwrap_or(&t).to_lowercase();
                format!("module_{}", file.trim_end_matches(".dll"))
            }),
            ("GetProcessHeap", _) => Some("process_heap".into()),
            ("TlsAlloc", _) => Some(format!("tls_slot_{:X}", s.to)),
            (_, Some((wide, kind))) => text(wide).map(|t| format!("{kind}_{t}")),
            _ => None,
        };
        // An unknown result is a use too: it may be a different one.
        vote(&mut found, s.to, name.unwrap_or_default(), api);
    }
    for (va, u) in found {
        let Some((name, api)) = u.filter(|u| !u.0.is_empty()) else { continue };
        if api == "GetProcAddress" {
            marks.extend(tables::mark(ctx, va, 1, name.clone(), "result of GetProcAddress"));
        }
        names.add(va, name, format!("Result of {api}"));
    }
}

/// `CreateFileW("log.txt", GENERIC_WRITE, .., CREATE_ALWAYS)`: only what is known.
fn remark(ctx: &Ctx, name: &str, params: &[Param], args: &[(Arg, u64)]) -> Option<String> {
    let mut out: Vec<String> = vec![];
    let mut telling = false;
    for (p, (a, _)) in params.iter().zip(args) {
        let shown = match (p, a) {
            (Param::Text(..), Arg::Text(t)) => Some(quote(t)),
            (Param::Text(wide, _), Arg::Const(va)) if *va > 0xFFFF => if *wide { ctx.view.wide(*va, 512) } else { ctx.view.text(*va, 512).map(str::to_string) }.map(|t| quote(&t)),
            (Param::Number | Param::Wide, Arg::Const(v)) if *v <= i32::MAX as u64 => Some(v.to_string()),
            (Param::Set(s), Arg::Const(v)) => s.name(*v as u32),
            _ => None,
        };
        telling |= shown.is_some();
        match shown {
            Some(s) => out.push(s),
            None if out.last().is_some_and(|l| l == "..") => {}
            None => out.push("..".into()),
        }
    }
    telling.then(|| format!("{name}({})", out.join(", ")))
}

fn quote(s: &str) -> String {
    let short: String = s.chars().take(60).collect();
    let more = if short.len() < s.len() { "…" } else { "" };
    format!("{:?}", format!("{short}{more}")).replace("\\\\", "\\")
}
