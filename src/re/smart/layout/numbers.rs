//! Arrays of floats, ascending tables, offset tables and byte order.
use super::{Input, Insight, Suggestion, Win, count, insight, printable};
use crate::re::{links::From, types::Anchor};
use std::ops::Range;

/// Most elements looked at in each direction.
const MAX: usize = 1024;

pub fn detect(input: &Input, w: &Win, out: &mut Vec<Insight>) {
    let found = floats(w, w.le).or_else(|| {
        let ours = ascending(input, w, w.le);
        // A loaded section has the byte order of its processor.
        if w.mapped {
            return ours.map(|a| a.0);
        }
        if ours.is_none()
            && let Some(f) = floats(w, !w.le)
        {
            return Some(f);
        }
        // Small steps carry over into the high byte now and then, which looks like a table read
        // the wrong way round. The right way round it goes on for longer.
        let theirs = ascending(input, w, !w.le);
        ours.into_iter().chain(theirs).reduce(|a, b| if b.1 > a.1 { b } else { a }).map(|a| a.0)
    });
    out.extend(found);
    if !w.mapped {
        out.extend(byte_order(w));
    }
}

fn order(le: bool) -> &'static str {
    if le { "" } else { "big-endian " }
}

/// "big-endian u32 table" as a title.
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn range(w: &Win, slot: usize, n: usize, ok: impl Fn(usize) -> bool) -> Range<usize> {
    let up = (1..=MAX).take_while(|k| slot.checked_sub(k * n).is_some_and(&ok)).count();
    let down = (0..MAX).take_while(|k| slot + (k + 1) * n <= w.b.len() && ok(slot + k * n)).count();
    slot - up * n..slot + down * n
}

fn number(w: &Win, i: usize, n: usize, le: bool) -> Option<f64> {
    let v = w.uint(i, n, le)?;
    Some(if n == 4 { f32::from_bits(v as u32) as f64 } else { f64::from_bits(v) })
}

/// Zero, or a magnitude people actually store.
pub fn plausible(v: f64) -> bool {
    v == 0.0 && v.is_sign_positive() || (1e-6..1.7e7).contains(&v.abs())
}

fn floats(w: &Win, le: bool) -> Option<Insight> {
    for (n, need) in [(4, 10), (8, 4)] {
        let need = if le == w.le { need } else { need * 3 / 2 };
        let Some(slot) = w.slot(n) else { continue };
        let ok = |i: usize| number(w, i, n, le).is_some_and(plausible);
        if !ok(slot) {
            continue;
        }
        let r = range(w, slot, n, ok);
        // Zeroes around an array are more likely padding than data.
        let zero = |i: usize| w.uint(i, n, le) == Some(0);
        let lead = r.clone().step_by(n).take_while(|&i| zero(i)).count();
        let tail = r.clone().step_by(n).rev().take_while(|&i| zero(i)).count();
        let r = r.start + n * lead..(r.end).saturating_sub(n * tail);
        if !r.contains(&slot) {
            continue;
        }
        // Judge the part near the cursor.
        let near = r.start.max(slot.saturating_sub(32 * n))..r.end.min(slot + 32 * n);
        let entries = near.len() / n;
        let used = near.clone().step_by(n).filter(|&i| !zero(i)).count();
        let raw: Vec<u64> = near.clone().step_by(n).filter_map(|i| w.uint(i, n, le)).collect();
        // Bytes counting up look like values that keep quadrupling.
        let unit = 1u64 << (n * 8 - 8);
        let counting = raw.windows(2).map(|p| p[0].abs_diff(p[1])).filter(|d| *d >= unit / 2 && (d % unit).min(unit - d % unit) < unit >> 6).count();
        let text = near.clone().step_by(n).filter(|&i| w.b[i..i + n].iter().filter(|&&c| printable(c)).count() >= n - 1).count();
        let mut seen = raw.clone();
        seen.sort_unstable();
        seen.dedup();
        // Doubles with short fractions look like floats with a zero before each.
        let halves = n == 4 && near.clone().step_by(4).filter(|&i| (w.off(i) - w.origin) % 8 == if le { 0 } else { 4 }).all(zero);
        if halves || counting * 3 > entries || !fractions(&raw, n) || !smooth(near.clone().step_by(n).filter_map(|i| number(w, i, n, le))) || used < need || used * 2 < entries || seen.len() < 4 || text * 3 > entries {
            continue;
        }
        let show: Vec<String> = (slot..r.end).step_by(n).take(4).filter_map(|i| number(w, i, n, le)).map(short).collect();
        let total = r.len() / n;
        let title = capital(&format!("{}f{} array, {} values", order(le), n * 8, count(w, &r, slot, n, MAX)));
        let source = format!("{} f{} values[{total}];\n", if le { "le" } else { "be" }, n * 8);
        let action = ("Apply template", Suggestion::Template { base: w.off(r.start), source });
        return Some(insight("layout.floats", title, format!("From the cursor: {}", show.join(", ")), w.span(r), if used >= 2 * need { 0.95 } else { 0.88 }, Some(action)));
    }
    None
}

/// Do the low bits look like the tail of a fraction rather than a second, smaller number?
fn fractions(values: &[u64], n: usize) -> bool {
    let used = values.iter().filter(|&&v| v != 0).count();
    let (mut small, mut twin, mut nearly) = (0, 0, 0);
    for &v in values.iter().filter(|&&v| v != 0) {
        let (low, rest, one) = if n == 4 { (v & 0xFFFF, v & 0x7F_FFFF, 1u64 << 23) } else { (v & 0xFFFF_FFFF, v & ((1 << 52) - 1), 1 << 52) };
        // Two 16-bit numbers side by side, or two floats read as one double.
        small += (1..0x200).contains(&low) as usize;
        twin += if n == 4 { plausible(f32::from_bits((low as u32) << 16 | 1) as f64) } else { plausible(f32::from_bits(low as u32) as f64) && low != 0 } as usize;
        // Whole powers of two are common, near misses are masks and small integers.
        let miss = rest.min(one - rest);
        nearly += (miss != 0 && miss < one >> 13) as usize;
    }
    small * 10 <= used && twin * 5 <= used * 2 && nearly * 5 <= used
}

/// Neighbouring measurements tend to have similar magnitudes.
fn smooth(values: impl Iterator<Item = f64>) -> bool {
    let logs: Vec<f64> = values.filter(|&v| v != 0.0).map(|v| v.abs().log2()).collect();
    let mut jumps: Vec<f64> = logs.windows(2).map(|p| (p[1] - p[0]).abs()).collect();
    jumps.sort_unstable_by(f64::total_cmp);
    jumps.get(jumps.len() / 2).is_some_and(|&m| m < 5.0)
}

fn short(v: f64) -> String {
    if v != 0.0 && v.abs() < 1e-3 {
        return format!("{v:.2e}");
    }
    if v == v.trunc() { format!("{v}") } else { format!("{v:.4}").trim_end_matches('0').to_string() }
}

/// A table of rising values, and how many it has.
fn ascending(input: &Input, w: &Win, le: bool) -> Option<(Insight, usize)> {
    for (n, need) in [(4, 10), (2, 24)] {
        let need = if le == w.le { need } else { need * 3 / 2 };
        let Some(slot) = w.slot(n) else { continue };
        let at = |i: usize| w.uint(i, n, le).unwrap_or(0);
        if slot + n > w.b.len() {
            continue;
        }
        let up = (1..=MAX).take_while(|k| slot.checked_sub(k * n).is_some_and(|i| at(i) < at(i + n))).count();
        let down = (1..MAX).take_while(|k| w.b.len() >= slot + (k + 1) * n && at(slot + k * n) > at(slot + (k - 1) * n)).count();
        let mut r = slot - up * n..slot + (down + 1) * n;
        // Whatever follows the table is often larger still, but by a leap.
        let leap = |i: usize| at(i + n) - at(i) > 0x1_0000 && at(i + n) > 64 * at(i).max(16);
        if let Some(i) = (slot..r.end - n).step_by(n).find(|&i| leap(i)) {
            r.end = i + n;
        }
        if let Some(i) = (r.start..slot).step_by(n).rev().find(|&i| leap(i)) {
            r.start = i + n;
        }
        let entries = r.len() / n;
        if entries < need {
            continue;
        }
        let mut steps: Vec<u64> = r.clone().step_by(n).skip(1).map(|i| at(i) - at(i - n)).collect();
        steps.sort_unstable();
        let typical = steps[steps.len() / 2];
        // Slow audio samples climb like this for a moment.
        if n == 4 && typical >= 0x1_0000 && entries < 32 {
            continue;
        }
        // Counting up by a fixed amount is plain to see.
        if steps[steps.len() / 10] == steps[steps.len() * 9 / 10] {
            continue;
        }
        let text = r.clone().step_by(n).filter(|&i| w.b[i..i + n].iter().all(|&c| printable(c) || c == 0) && at(i) > 0xFFF).count();
        if text * 2 > entries {
            continue;
        }
        let values: Vec<u64> = r.clone().step_by(n).map(at).collect();
        if n == 4 && !single(&values, up == MAX) {
            continue;
        }
        let shown = count(w, &r, slot, n, MAX);
        let (first, last) = (at(r.start), at(r.end - n));
        let kind = format!("{}u{}", order(le), n * 8);
        if let Some((t, Some(to))) = super::table(input, w, slot, le).filter(|(t, _)| t.size == n as u64) {
            let from = match t.from {
                From::Anchor(Anchor::File) => "the start of the file".into(),
                From::Anchor(Anchor::Itself) => "itself".into(),
                _ => format!("{:X}", t.base),
            };
            let detail = format!("Entry {} leads to {to:X}, counting from {from}", (w.off(slot) - t.range.start) / t.size);
            return Some((insight("layout.offsets", t.say(), detail, t.range, 0.93, Some(("Follow", Suggestion::Goto(to)))), entries));
        }
        // Skip the first entry, which is often a header.
        if let Some(img) = input.image.filter(|i| n == 4 && w.mapped && super::is_pe(i)) {
            let code = |v: u64| img.sections.iter().any(|s| s.exec && img.base.wrapping_add(v).checked_sub(s.va).is_some_and(|d| d < s.vsize));
            if values.len() >= 24 && values[1..].iter().filter(|&&v| code(v)).count() * 20 >= (values.len() - 1) * 19 {
                let action = img.va_to_offset(img.base.wrapping_add(at(slot))).filter(|_| code(at(slot))).map(|o| ("Follow", Suggestion::Goto(o)));
                let detail = format!("Ascending from {first:X} to {last:X}, all inside executable sections");
                return Some((insight("layout.ascending", format!("{shown} code RVAs"), detail, w.span(r), 0.95, action), entries));
            }
        }
        // Short climbs are everywhere in pixels, fonts and small headers.
        if entries < 2 * need {
            continue;
        }
        let title = capital(&format!("ascending {kind} table, {shown} entries"));
        let detail = format!("{first:X} to {last:X}, typical step {typical:X}");
        return Some((insight("layout.ascending", title, detail, w.span(r.clone()), 0.88, Some(("Select table", Suggestion::Select(w.span(r))))), entries));
    }
    None
}

/// Rules out pairs of 16-bit numbers and byte tables, which also ascend as 32-bit words.
fn single(v: &[u64], open: bool) -> bool {
    let steps = v.len() - 1;
    let rises = |shift: u32, mask: u64| v.windows(2).filter(|p| p[0] >> shift & mask < p[1] >> shift & mask).count();
    if rises(16, 0xFFFF) * 10 >= steps * 9 && rises(0, 0xFFFF) * 10 >= steps * 7 {
        return false;
    }
    // Two channels of sound: the upper one climbs while the lower one drifts. In a table with
    // steps this large the lower halves are either all alike or all over the place.
    let drift = v.windows(2).filter(|p| (1..0x1000).contains(&((p[1] as i16).wrapping_sub(p[0] as i16).unsigned_abs()))).count();
    let climbs = v.windows(2).filter(|p| p[1] - p[0] >= 0x8000).count();
    if climbs * 2 > steps && drift * 2 > steps {
        return false;
    }
    // Large values are only believable as sorted hashes, whose low bits are random.
    let large = v[v.len() - 1] >= 1 << 28;
    let mut low: Vec<u64> = v.iter().take(64).map(|v| v & 0xFF).collect();
    low.sort_unstable();
    low.dedup();
    let odd = rises(0, 0xFF) * 10;
    // Hashes spread over the whole range, so the first is not far from zero. Two channels of
    // sound climb from anywhere.
    let far = !open && v[0] > (v[steps] - v[0]) / steps as u64 * 16;
    !large || !far && v.len() >= 16 && low.len() * 10 >= v.len().min(64) * 7 && (steps * 3..steps * 7).contains(&odd)
}

/// Small integers show their byte order: the zeroes are on the significant side.
fn byte_order(w: &Win) -> Option<Insight> {
    let slot = w.slot(4)?;
    let from = slot - slot.min(512) / 4 * 4;
    let (mut ours, mut theirs, mut words) = (0, 0, 0);
    let (mut high, mut low) = ([false; 256], [false; 256]);
    let (mut runs, mut wide) = (0, 0);
    for i in (from..w.b.len().min(slot + 512)).step_by(4) {
        let (Some(a), Some(b)) = (w.uint(i, 4, w.le), w.uint(i, 4, !w.le)) else { break };
        if a == 0 {
            continue;
        }
        words += 1;
        ours += (a < 0x1_0000) as usize;
        if b < 0x1_0000 {
            theirs += 1;
            // Rows of a bitmap: all set bits side by side.
            wide += (b >= 16) as usize;
            runs += (b >= 16 && (b + (b & b.wrapping_neg())).is_power_of_two()) as usize;
            high[(b >> 8) as usize] = true;
            low[(b & 0xFF) as usize] = true;
        }
    }
    let kinds = |s: &[bool; 256]| s.iter().filter(|&&x| x).count();
    // The low byte of real numbers varies at least as much as the high one.
    if runs * 2 > wide || theirs < 10 || theirs < 8 * ours || theirs * 4 < words || kinds(&low) < 4 || kinds(&low) < kinds(&high) {
        return None;
    }
    let name = if w.le { "Big-endian" } else { "Little-endian" };
    let detail = format!("{theirs} of {words} words nearby are small numbers that way, {ours} the way they are read now");
    Some(insight("layout.endian", format!("{name} data"), detail, w.span(from..w.b.len().min(slot + 512)), 0.88, None))
}
