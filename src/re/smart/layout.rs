//! Structure around the cursor: pointers, tables, prefixed strings and repeating records.
//!
//! Every detector reads one bounded window and gives up early. Whatever explains the bytes
//! most specifically wins: a resolved pointer beats "8-byte records".
mod numbers;
mod pointers;
mod records;
mod sized;

pub use numbers::plausible;

use super::{Input, Insight, RegionKind, Suggestion};
use crate::re::{
    image::{Image, Section},
    links,
    types::{Env, Marks, Types},
};
use std::{borrow::Cow, ops::Range};

/// Bytes read on each side of the cursor. Unedited files hand this out without copying.
const REACH: u64 = 16 << 10;

/// The bytes around the cursor, clipped to the section or header they belong to.
struct Win<'a> {
    b: Cow<'a, [u8]>,
    /// File offset of `b[0]`.
    at: u64,
    /// Index of the cursor in `b`.
    cur: usize,
    /// Start and end of the enclosing section, header or file.
    bounds: Range<u64>,
    /// File offset that natural alignment is counted from.
    origin: u64,
    le: bool,
    /// Inside a section the loader maps.
    mapped: bool,
    exec: bool,
    /// The user picked the range, so tables end where the selection does.
    picked: bool,
}

impl Win<'_> {
    fn new<'a>(input: &Input<'a>) -> Option<Win<'a>> {
        let len = input.snap.len();
        let picked = input.selection.clone().map(|s| s.start..s.end.min(len)).filter(|s| s.start < s.end && s.end - s.start >= 16);
        let cursor = picked.as_ref().map_or(input.cursor, |s| input.cursor.clamp(s.start, s.end - 1));
        if cursor >= len {
            return None;
        }
        let clip = |r: Range<u64>| r.start.min(len)..r.end.min(len);
        let section = input.image.and_then(|i| i.sections.iter().find(|s| s.va != 0 && s.name != "headers" && s.range().contains(&cursor)));
        // Bytes past `vsize` are padding up to the file alignment.
        let mapped_end = |s: &Section| s.offset.saturating_add(s.size.min(s.vsize.max(1)));
        if section.is_some_and(|s| cursor >= mapped_end(s)) {
            return None;
        }
        let (mut bounds, mapped, exec) = match (section, input.image) {
            (Some(s), _) => (clip(s.offset..mapped_end(s)), true, s.exec),
            (None, Some(i)) => (i.regions.iter().map(|r| clip(r.range.clone())).find(|r| r.contains(&cursor)).unwrap_or(0..len), false, false),
            _ => (0..len, false, false),
        };
        let origin = if section.is_some() { bounds.start } else { 0 };
        if let Some(s) = &picked {
            bounds = s.start..s.end;
        }
        let at = cursor.saturating_sub(REACH).max(bounds.start);
        let b = input.snap.slice(at..(cursor + REACH).min(bounds.end));
        let code = |k: Option<RegionKind>| section.is_none() && k == Some(RegionKind::Code);
        let exec = exec || code(input.model.and_then(|m| m.region_at(cursor)).filter(|r| r.confidence >= 0.8).map(|r| r.kind));
        Some(Win { cur: (cursor - at) as usize, b, at, bounds, origin, le: section.map_or(input.little_endian, |_| !input.image.is_some_and(|i| i.big_endian)), mapped, exec, picked: picked.is_some() })
    }

    fn uint(&self, i: usize, n: usize, le: bool) -> Option<u64> {
        uint(self.b.get(i..i.checked_add(n)?)?, le)
    }

    /// Index of the `n`-byte aligned slot holding the cursor.
    fn slot(&self, n: usize) -> Option<usize> {
        self.cur.checked_sub(((self.at + self.cur as u64 - self.origin) % n as u64) as usize)
    }

    fn off(&self, i: usize) -> u64 {
        self.at + i as u64
    }

    fn span(&self, r: Range<usize>) -> Range<u64> {
        self.off(r.start)..self.off(r.end)
    }
}

fn uint(b: &[u8], le: bool) -> Option<u64> {
    let fold = |a: u64, &x: &u8| a << 8 | x as u64;
    (b.len() <= 8).then(|| if le { b.iter().rev().fold(0, fold) } else { b.iter().fold(0, fold) })
}

fn printable(c: u8) -> bool {
    (0x20..0x7F).contains(&c)
}

fn textual(c: u8) -> bool {
    printable(c) || matches!(c, b'\t' | b'\n' | b'\r')
}

/// A literal starting exactly at `offset`, quoted and shortened.
fn literal(input: &Input, offset: u64) -> Option<String> {
    let b = input.snap.slice(offset..offset.saturating_add(160));
    let narrow = b.iter().take_while(|&&c| textual(c)).count();
    let wide = b.chunks_exact(2).take_while(|c| c[1] == 0 && textual(c[0])).count();
    let ends = |i: usize| b.get(i).is_none_or(|&c| c == 0) || i >= 158;
    let s: String = if narrow >= 4 && ends(narrow) {
        b[..narrow].iter().map(|&c| c as char).collect()
    } else if wide >= 3 && ends(wide * 2) {
        b.chunks_exact(2).take(wide).map(|c| c[0] as char).collect()
    } else {
        return None;
    };
    let short: String = s.chars().take(40).collect();
    Some(format!("{:?}{}", short.trim_end(), if s.len() > 40 { "…" } else { "" }))
}

fn insight(id: &'static str, title: impl Into<String>, detail: impl Into<String>, range: Range<u64>, confidence: f32, action: Option<(&str, Suggestion)>) -> Insight {
    Insight { id, title: title.into(), detail: detail.into(), range: Some(range), confidence, action: action.map(|(l, s)| (l.into(), s)) }
}

/// Number of entries in `r`, with a plus when the walk from `slot` was cut short.
fn count(w: &Win, r: &Range<usize>, slot: usize, n: usize, max: usize) -> String {
    let start = (slot - r.start) / n >= max || r.start < n && w.at > w.bounds.start;
    let end = (r.end - slot) / n >= max || w.b.len() - r.end < n && w.off(w.b.len()) < w.bounds.end;
    format!("{}{}", r.len() / n, if start || end { "+" } else { "" })
}

/// The table of offsets or addresses at index `i`, if there is one, and the place in the file that
/// this entry leads to.
fn table(input: &Input, w: &Win, i: usize, le: bool) -> Option<(links::Table, Option<u64>)> {
    let none = (Types::default(), Marks::default());
    let (types, marks) = input.known.unwrap_or((&none.0, &none.1));
    let env = Env { snap: input.snap, types, image: input.image.map(|i| &**i), big_endian: !le };
    let input = links::Input { env, marks, here: None };
    let mut t = links::table(&input, w.off(i)).filter(|t| !matches!(t.beside, Some(links::Beside::List(_))))?;
    let target = t.leads(&input, w.off(i))?.1;
    // The user may have picked a part of it.
    let cut = w.bounds.start.saturating_sub(t.range.start).next_multiple_of(t.size);
    t.range = t.range.start + cut..t.range.end.min(w.bounds.end);
    t.count = t.range.end.saturating_sub(t.range.start) / t.size;
    t.range.contains(&w.off(i)).then_some((t, target))
}

/// Whether it is a module of Windows, with its headers or without.
fn is_pe(image: &Image) -> bool {
    image.format.starts_with("PE") || image.format == links::bases::FORMAT
}

pub fn detect(input: &Input) -> Vec<Insight> {
    let Some(w) = Win::new(input) else { return vec![] };
    let mut out = vec![];
    pointers::detect(input, &w, &mut out);
    // A resolved table explains the bytes; anything found by statistics would only repeat it.
    if out.iter().any(|i: &Insight| i.confidence >= 0.9 && i.id != "layout.pointer") || w.exec {
        return out;
    }
    sized::detect(input, &w, &mut out);
    if out.is_empty() {
        numbers::detect(input, &w, &mut out);
    }
    if out.iter().all(|i| i.id == "layout.pointer" || i.id == "layout.endian") {
        records::detect(input, &w, &mut out);
    }
    out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    out
}

#[cfg(test)]
mod tests;
