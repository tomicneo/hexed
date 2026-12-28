//! One answer out of many: which detectors run where, what contradicts what, and the order.
use super::{Input, Insight, RegionKind, Suggestion, code, encoding, layout, resource};
use std::ops::Range;

/// More than this is a list to read, not an answer.
const MOST: usize = 4;
/// Below this an insight is wrong too often to interrupt anyone.
const FLOOR: f32 = 0.7;

/// The longest title that still reads as one.
const TITLE: usize = 400;

/// Build shared tables off the UI thread.
pub fn warm() {
    code::warm();
    encoding::warm();
}

pub fn live(input: &Input) -> Vec<Insight> {
    let len = input.snap.len();
    let selection = input.selection.clone().map(|s| s.start.min(len)..s.end.min(len)).filter(|s| s.start < s.end);
    let focus = match &selection {
        Some(s) => s.clone(),
        None if input.cursor < len => input.cursor..input.cursor + 1,
        None => return vec![],
    };
    let input = Input { selection, ..*input };
    let mut found = match place(&input, &focus) {
        Place::Blank => vec![],
        // Statistics on flat data only find accidents.
        Place::Packed => encoding::known(&input),
        Place::Code => {
            let mut out = code::detect(&input);
            if out.is_empty() {
                out = layout::detect(&input);
            }
            // Instructions explain their own bytes, so only exact matches may add to them.
            out.extend(if out.is_empty() || input.selection.is_some() { encoding::detect(&input) } else { encoding::known(&input) });
            out
        }
        Place::Data => data(&input),
    };
    found.retain(|i| fits(i, len));
    settle(&mut found, &focus);
    found
}

/// Damaged or patched tables, and an image parsed before an edit, can point anywhere.
fn fits(i: &Insight, len: u64) -> bool {
    let inside = |r: &Range<u64>| r.start < r.end && r.end <= len;
    i.range.as_ref().is_none_or(inside)
        && match &i.action {
            Some((_, Suggestion::Goto(o))) => *o < len,
            Some((_, Suggestion::Select(r) | Suggestion::Decode { range: r, .. })) => inside(r),
            Some((_, Suggestion::Template { base, .. })) => *base < len,
            _ => true,
        }
}

fn data(input: &Input) -> Vec<Insight> {
    let resource = resource::detect(input);
    let settled = resource.as_ref().is_some_and(|r| r.settled);
    let mut out: Vec<Insight> = resource.into_iter().map(|r| r.insight).collect();
    if !settled {
        out.extend(code::delay_slot(input));
        out.extend(layout::detect(input));
        // The header panel names every field here; coincidences between them mean nothing.
        let headers = input.image.and_then(|i| i.section_at(input.cursor)).is_some_and(|s| s.name == "headers");
        out.retain(|i| !headers || judge(i.id).0 != Claim::Pattern && !matches!(i.id, "layout.offset" | "layout.block"));
    }
    let explained = !out.is_empty() && input.selection.is_none();
    out.extend(if explained { encoding::known(input) } else { encoding::detect(input) });
    out
}

enum Place {
    Code,
    Data,
    /// Compressed, encrypted or media.
    Packed,
    /// Filler that says nothing.
    Blank,
}

fn place(input: &Input, focus: &Range<u64>) -> Place {
    // A selection of filler is a deliberate question; the cursor passing over it is not.
    if input.selection.is_none() {
        let near = input.snap.slice(focus.start.saturating_sub(16)..focus.start.saturating_add(17));
        if near.iter().all(|&b| b == near[0]) {
            return Place::Blank;
        }
    }
    let region = input.model.and_then(|m| m.region_at(focus.start));
    if region.is_some_and(|r| matches!(r.kind, RegionKind::Compressed | RegionKind::Encrypted | RegionKind::Media) && r.confidence >= 0.7) {
        return Place::Packed;
    }
    let exec = input.image.and_then(|i| i.section_at(focus.start)).is_some_and(|s| s.exec);
    if exec || region.is_some_and(|r| r.kind == RegionKind::Code) { Place::Code } else { Place::Data }
}

/// What an insight claims, which decides what it can stand next to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Claim {
    /// Read from the file's own tables, matched exactly, or followed through the code.
    Fact,
    /// Inferred from regularity alone. True of the bytes, unless something explains them better.
    Pattern,
    /// Where the cursor is, not what the bytes mean.
    Context,
}

/// Claim, and how much an expert gains from hearing it, 0..=1.
fn judge(id: &str) -> (Claim, f32) {
    use Claim::*;
    match id {
        "code.function" => (Context, 0.3),
        "resource" => (Context, 0.7),
        "xor" | "checksum" => (Pattern, 1.0),
        "layout.records" => (Pattern, 0.8),
        "layout.fields" => (Pattern, 0.7),
        "layout.floats" => (Pattern, 0.8),
        "layout.ascending" | "layout.endian" => (Pattern, 0.6),
        "layout.string" | "hex-digest" => (Pattern, 0.6),
        // What people open a debugger for.
        "api-hash" | "code.apihash" | "code.stackstring" | "code.xorloop" | "code.antidebug" | "code.antivm" | "code.syscall" => (Fact, 1.0),
        "crypto-table" | "crypto-constant" | "compressed" | "encoded-text" => (Fact, 1.0),
        "code.cookie" | "code.fastfail" | "code.crash" | "code.timing" => (Fact, 0.7),
        "code.result" | "code.teb" => (Fact, 0.8),
        _ => (Fact, 0.9),
    }
}

/// Drop what is weak, contradicted or said twice, then order the rest.
fn settle(found: &mut Vec<Insight>, focus: &Range<u64>) {
    let touches = |i: &Insight| i.range.as_ref().is_none_or(|r| r.start < focus.end && focus.start < r.end);
    let score = |i: &Insight| i.confidence * judge(i.id).1 * if touches(i) { 1.0 } else { 0.85 };
    // One short prefix that happens to fit is common; the user pointing at it makes it likelier.
    let picked = focus.end - focus.start > 1;
    found.retain(|i| i.confidence >= if i.id == "layout.string" && !picked { 0.9 } else { FLOOR });
    found.sort_by(|a, b| score(b).total_cmp(&score(a)));
    let code = found.iter().any(|i| i.id.starts_with("code."));
    // Facts are settled first: regularity is only what a table of facts looks like from afar.
    found.sort_by_key(|i| judge(i.id).0 == Claim::Pattern);
    let mut kept: Vec<Insight> = vec![];
    for i in found.drain(..) {
        let clash = |k: &Insight| {
            let overlap = match (&i.range, &k.range) {
                (Some(a), Some(b)) => a.start < b.end && b.start < a.end,
                _ => false,
            };
            overlap && match (judge(i.id).0, judge(k.id).0) {
                // The template for the records just named is a second button, not a second opinion.
                (Claim::Pattern, Claim::Pattern) => (k.id, i.id) != ("layout.records", "layout.fields"),
                (Claim::Pattern, Claim::Fact) => true,
                (Claim::Fact, Claim::Fact) => topic(i.id) == topic(k.id) && (i.range == k.range || topic(i.id) == "pointer"),
                _ => false,
            }
        };
        let foreign = code && judge(i.id).0 == Claim::Pattern;
        // Several calls in a selection are a list; two of a kind make the point.
        let crowd = kept.iter().filter(|k| k.id == i.id).count() >= 2 || kept.iter().any(|k| k.title == i.title);
        if !foreign && !crowd && !kept.iter().any(clash) {
            kept.push(tidy(i));
        }
    }
    kept.sort_by(|a, b| score(b).total_cmp(&score(a)));
    kept.truncate(MOST);
    *found = kept;
}

/// Decorated C++ names run to hundreds of characters.
fn tidy(mut i: Insight) -> Insight {
    if i.title.chars().count() > TITLE {
        i.title = i.title.chars().take(TITLE - 1).chain(['…']).collect();
    }
    i
}

/// Detectors in different families that recognise the same thing.
fn topic(id: &str) -> &str {
    match id {
        "code.apihash" => "api-hash",
        "layout.import" | "layout.pointer" | "layout.functions" | "layout.pointers" => "pointer",
        _ => id,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insight(id: &'static str, range: Range<u64>, confidence: f32) -> Insight {
        Insight { id, title: id.into(), detail: id.into(), range: Some(range), confidence, action: None }
    }

    fn settled(mut v: Vec<Insight>) -> Vec<&'static str> {
        settle(&mut v, &(100..101));
        v.iter().map(|i| i.id).collect()
    }

    #[test]
    fn facts_beat_patterns_over_the_same_bytes() {
        assert_eq!(settled(vec![insight("layout.records", 0..400, 0.94), insight("layout.unwind", 96..108, 0.98)]), ["layout.unwind"]);
        // Even a less certain one, because regularity is what a table looks like.
        assert_eq!(settled(vec![insight("xor", 90..160, 0.95), insight("layout.pointer", 96..104, 0.75)]), ["layout.pointer"]);
    }

    #[test]
    fn no_records_inside_code() {
        let v = settled(vec![insight("layout.records", 0..90, 0.94), insight("code.function", 50..400, 0.97), insight("layout.ascending", 300..400, 0.9)]);
        assert_eq!(v, ["code.function"]);
    }

    #[test]
    fn one_pattern_and_its_template() {
        let v = settled(vec![insight("layout.fields", 0..400, 0.8), insight("layout.floats", 80..200, 0.88), insight("layout.records", 0..400, 0.94)]);
        assert_eq!(v, ["layout.records", "layout.fields"]);
    }

    #[test]
    fn weak_and_repeated_claims_go() {
        assert!(settled(vec![insight("xor", 90..120, 0.65)]).is_empty());
        assert_eq!(settled(vec![insight("api-hash", 98..102, 0.95), insight("code.apihash", 98..102, 0.95)]).len(), 1);
        assert_eq!(settled((0..6).map(|i| insight(if i % 2 == 0 { "code.call" } else { "code.virtual" }, 100 - i..105 + i, 0.95)).collect()).len(), 2);
    }

    #[test]
    fn at_most_four_and_context_last() {
        let ids = ["code.function", "code.call", "code.result", "code.guard", "code.peb", "code.stackstring", "crypto-constant"];
        let v = settled(ids.iter().map(|id| insight(id, 99..104, 0.9)).collect());
        assert_eq!(v.len(), 4);
        assert!(!v.contains(&"code.function"));
        assert_eq!(settled(vec![insight("code.function", 0..200, 0.97), insight("code.result", 99..103, 0.75)]), ["code.result", "code.function"]);
    }

    #[test]
    fn nothing_points_outside_the_file() {
        let mut i = insight("code.function", 10..20, 0.9);
        assert!(fits(&i, 20) && !fits(&i, 19));
        i.action = Some(("Follow".into(), Suggestion::Goto(20)));
        assert!(!fits(&i, 20));
    }

    #[test]
    fn long_names_are_cut() {
        let mut i = insight("layout.import", 0..8, 0.9);
        i.title = "é".repeat(TITLE + 100);
        assert_eq!(tidy(i).title.chars().count(), TITLE);
    }
}
