//! Hidden or encoded data around the cursor or in the selection.
//!
//! Every family reads small windows of its own and returns early; `detect` only ranks.
mod armor;
mod checksum;
mod constants;
mod packed;
mod secrets;
mod text;
mod xor;

use super::{Input, Insight, RegionKind, Suggestion};
use crate::core::buffer::Snapshot;
use std::{borrow::Cow, ops::Range};

/// Insights beyond this many are noise by definition.
const LIMIT: usize = 4;

struct Ctx<'a> {
    snap: &'a Snapshot,
    /// The selection, or the single byte under the cursor.
    focus: Range<u64>,
    selected: bool,
    /// Inside code, according to the image or the survey.
    exec: bool,
    /// The image or the survey knows what kind of region this is.
    mapped: bool,
}

impl Ctx<'_> {
    fn len(&self) -> usize {
        (self.focus.end - self.focus.start) as usize
    }

    /// Up to `before` bytes ahead of the focus and `after` from its start, with the
    /// index of the focus and the file offset of the first byte.
    fn window(&self, before: u64, after: u64) -> (Cow<'_, [u8]>, usize, u64) {
        let base = self.focus.start.saturating_sub(before);
        (self.snap.slice(base..self.focus.start.saturating_add(after)), (self.focus.start - base) as usize, base)
    }
}

/// Build the shared tables ahead of the first cursor move.
pub fn warm() {
    text::model();
    checksum::warm();
    constants::warm();
}

pub fn detect(input: &Input) -> Vec<Insight> {
    run(input, true)
}

/// Only what is recognised by content, for bytes that already have an explanation.
pub fn known(input: &Input) -> Vec<Insight> {
    run(input, false)
}

fn run(input: &Input, guess: bool) -> Vec<Insight> {
    let len = input.snap.len();
    let selection = input.selection.clone().map(|s| s.start.min(len)..s.end.min(len)).filter(|s| s.start + 1 < s.end);
    let selected = selection.is_some();
    let focus = selection.unwrap_or(input.cursor..input.cursor.saturating_add(1));
    if focus.end > len {
        return vec![];
    }
    let section = input.image.and_then(|i| i.section_at(focus.start));
    let region = input.model.and_then(|m| m.region_at(focus.start)).filter(|r| r.confidence > 0.8);
    let exec = section.is_some_and(|s| s.exec) || region.is_some_and(|r| r.kind == RegionKind::Code);
    let mapped = section.is_some() || region.is_some();
    let ctx = Ctx { snap: input.snap, focus, selected, exec, mapped };
    let mut out = vec![];
    constants::detect(&ctx, &mut out);
    secrets::detect(&ctx, &mut out);
    packed::detect(&ctx, &mut out);
    armor::detect(&ctx, &mut out);
    if guess && out.is_empty() {
        checksum::detect(&ctx, &mut out);
    }
    // Anything recognised so far explains the bytes; a cipher on top would be a coincidence.
    if guess && out.is_empty() {
        xor::detect(&ctx, &mut out);
    }
    out.sort_by(|a, b| b.confidence.total_cmp(&a.confidence));
    out.truncate(LIMIT);
    out
}

#[cfg(test)]
const FAMILIES: [(&str, fn(&Ctx, &mut Vec<Insight>)); 6] = [
    ("constants", constants::detect),
    ("secrets", secrets::detect),
    ("packed", packed::detect),
    ("armor", armor::detect),
    ("checksum", checksum::detect),
    ("xor", xor::detect),
];

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

/// Without spaces, for the clipboard. Payloads run to tens of kilobytes, so no formatting.
fn hex_string(b: &[u8]) -> String {
    let digit = |n: u8| b"0123456789ABCDEF"[n as usize & 15] as char;
    b.iter().flat_map(|&x| [digit(x >> 4), digit(x)]).collect()
}

/// Sizes the way people say them.
fn size(n: u64) -> String {
    match n {
        0..1024 => format!("{n} bytes"),
        1024..1_048_576 => format!("{:.1} KB", n as f64 / 1024.0),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.0),
    }
}

/// `text` in quotes, shortened, with control characters blanked.
fn quote(text: &str) -> String {
    const MAX: usize = 48;
    let clean: String = text.trim_matches(['\0', ' ', '\r', '\n', '\t']).chars().take(MAX + 1).map(|c| if c.is_control() { ' ' } else { c }).collect();
    match clean.char_indices().nth(MAX) {
        Some((i, _)) => format!("\"{}…\"", &clean[..i]),
        None => format!("\"{clean}\""),
    }
}

/// What a decoded payload turned out to be.
struct Payload {
    /// Noun phrase for a title, such as "PE executable".
    kind: &'static str,
    text: Option<String>,
}

/// Recognise decoded bytes by content. `None` means they could be anything.
fn payload(b: &[u8]) -> Option<Payload> {
    const MAGIC: &[(&[u8], &str)] = &[
        (b"\x7FELF", "ELF executable"),
        (b"\x89PNG\r\n", "PNG image"),
        (b"\xFF\xD8\xFF", "JPEG image"),
        (b"GIF8", "GIF image"),
        (b"PK\x03\x04", "ZIP archive"),
        (b"MSCF\0\0\0\0", "cabinet"),
        (b"Rar!\x1A\x07", "RAR archive"),
        (b"7z\xBC\xAF\x27\x1C", "7-Zip archive"),
        (b"%PDF-", "PDF document"),
        (b"\0\x01\0\0\0\xFF\xFF\xFF\xFF", ".NET serialized object"),
        (b"\xAC\xED\0\x05", "Java serialized object"),
    ];
    let known = |kind| Some(Payload { kind, text: None });
    if let Some(m) = MAGIC.iter().find(|m| b.starts_with(m.0)) {
        return known(m.1);
    }
    if b.starts_with(b"MZ") && (b.len() < 64 || (64..4096).contains(&le32(b, 0x3C).unwrap_or(0))) {
        return known("PE executable");
    }
    let der = match *b {
        [0x30, 0x82, hi, lo, 0x30 | 0x02 | 0x06, ..] => u16::from_be_bytes([hi, lo]) as usize + 4 <= b.len(),
        [0x30, n @ 8..=0x7F, 0x30 | 0x02 | 0x06, ..] => n as usize + 2 == b.len(),
        [0x30, 0x81, n, 0x30 | 0x02 | 0x06, ..] => n as usize + 3 == b.len(),
        _ => false,
    };
    if der {
        return known("DER structure");
    }
    if let Some(s) = packed::probe(b).filter(|s| s.sure) {
        return known(s.name);
    }
    if text::is_text(b) {
        return Some(Payload { kind: "text", text: Some(b.iter().map(|&c| c as char).collect()) });
    }
    let narrow: Vec<u8> = b.chunks_exact(2).filter(|c| c[1] == 0).map(|c| c[0]).collect();
    (b.len() >= 12 && b.len() % 2 == 0 && narrow.len() == b.len() / 2 && text::is_text(&narrow))
        .then(|| Payload { kind: "UTF-16 text", text: Some(narrow.iter().map(|&c| c as char).collect()) })
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn distinct(b: &[u8]) -> usize {
    let mut seen = [false; 256];
    b.iter().for_each(|&x| seen[x as usize] = true);
    seen.iter().filter(|&&s| s).count()
}

fn insight(id: &'static str, title: String, detail: String, range: Range<u64>, confidence: f32, action: Option<(&str, Suggestion)>) -> Insight {
    Insight { id, title, detail, range: Some(range), confidence, action: action.map(|(l, s)| (l.to_string(), s)) }
}

#[cfg(test)]
mod tests;
