//! Source positions that Rust code carries for panic messages.
use super::view::{Names, View, word};
use crate::core::jobs::Token;
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

/// Address of a `core::panic::Location` to its file and line.
pub struct Location {
    pub va: u64,
    file: String,
    line: u32,
    column: u32,
}

const MAX: usize = 1 << 18;

pub fn find(view: &View, token: &Token) -> Vec<Location> {
    let p = view.ptr;
    let mut out: Vec<Location> = vec![];
    let is_path = |b: &[u8]| b.ends_with(b".rs") && b.iter().all(|c| (0x20..0x7F).contains(c));
    for part in view.parts.iter().filter(|p| !p.exec) {
        // Every path is found once first; most programs have none, and are done here.
        if memchr::memmem::find(&part.data, b".rs").is_none() && out.is_empty() && view.parts.iter().all(|q| q.exec || memchr::memmem::find(&q.data, b".rs").is_none()) {
            return out;
        }
        let skew = (part.va.wrapping_neg() % p as u64) as usize;
        let size = 2 * p + 8;
        let data = &part.data[..];
        let mut found: Vec<Location> = (0..data.len().saturating_sub(skew) / p)
            .into_par_iter()
            .with_min_len(1 << 14)
            .filter_map(|k| {
                let at = skew + k * p;
                let b = data.get(at..at + size)?;
                let n = word(&b[p..], p);
                let (line, column) = (u32::from_le_bytes(b[2 * p..2 * p + 4].try_into().unwrap()), u32::from_le_bytes(b[2 * p + 4..].try_into().unwrap()));
                if !(4..1024).contains(&n) || !(1..1 << 20).contains(&line) || !(1..1 << 14).contains(&column) || token.cancelled() {
                    return None;
                }
                let file = view.bytes(word(b, p), n as usize).filter(|f| is_path(f))?;
                Some(Location { va: part.va + at as u64, file: brief(std::str::from_utf8(file).ok()?), line, column })
            })
            .collect();
        out.append(&mut found);
    }
    out.truncate(MAX);
    out
}

/// Drop the part of a path that only says where the standard library or a crate was unpacked.
fn brief(path: &str) -> String {
    let path = path.replace('\\', "/");
    let tail = |from: usize| path[from..].split_once('/').map(|s| s.1.to_string());
    if path.starts_with("/rustc/") {
        return tail(7).unwrap_or(path);
    }
    if let Some(i) = path.find("/registry/src/") {
        return tail(i + 14).unwrap_or(path);
    }
    path
}

/// The standard library's own positions say little about the function that panics.
fn library(file: &str) -> bool {
    file.starts_with("library/") || file.contains("/rustlib/src/")
}

pub fn report(view: &View, list: &[Location], watched: &[(u64, u64)], function: impl Fn(u64) -> Option<u64>, names: &mut Names, notes: &mut Vec<(u64, String)>) {
    let at: HashMap<u64, &Location> = list.iter().map(|l| (l.va, l)).collect();
    for l in list {
        let name = l.file.rsplit('/').next().unwrap_or(&l.file);
        names.add(l.va, format!("{name}:{}:{}", l.line, l.column), format!("Source position for a panic: {}", l.file));
    }
    let mut by: HashMap<u64, Vec<&Location>> = HashMap::new();
    for (from, to) in watched {
        let Some(l) = at.get(to) else { continue };
        notes.extend(view.off(*from).map(|o| (o, format!("{}:{}:{}", l.file, l.line, l.column))));
        if !library(&l.file)
            && let Some(f) = function(*from)
        {
            by.entry(f).or_default().push(l);
        }
    }
    for (f, list) in by {
        let files: HashSet<&str> = list.iter().map(|l| l.file.as_str()).collect();
        // Several files mean inlined code, and no telling which one is the function's own.
        if files.len() == 1
            && let Some(o) = view.off(f)
        {
            let lines = list.iter().map(|l| l.line);
            let (low, high) = (lines.clone().min().unwrap_or(0), lines.max().unwrap_or(0));
            let span = if low == high { format!("line {low}") } else { format!("lines {low} to {high}") };
            notes.push((o, format!("Can panic in {}, {span}", list[0].file)));
        }
    }
}
