//! What begins at a place. Only a beginning says that a number was meant to lead there:
//! nearly every small number is inside of something.
use super::Input;
use crate::re::types::{Prim, Type};

/// Something that begins at a place, by kind, the most telling first. Entries of one table are all
/// of one kind.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// The number and name of an imported function.
    Import,
    /// ASCII or UTF-16, up to its end.
    Text,
    Function,
    /// Something else that is known to start here.
    Known,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::Import, Kind::Text, Kind::Function, Kind::Known];

    /// How often a random number up to the size of a module lands on the beginning of one, in
    /// the worst of nine out of ten files of Windows. `tests/links.rs` measures it.
    pub fn chance(self) -> f64 {
        match self {
            Kind::Text => 0.029,
            Kind::Function => 0.05,
            Kind::Import => 0.005,
            Kind::Known => 0.022,
        }
    }

    /// The type of what lies at `targets`, which all are of this kind.
    pub(super) fn ty(self, input: &Input, targets: &[u64]) -> Type {
        let first = targets.first();
        match self {
            Kind::Text => Type::text(first.and_then(|&t| text(input, t)).unwrap_or(1)),
            Kind::Function => Type::Function,
            Kind::Import => Type::Named("IMAGE_IMPORT_BY_NAME".into()),
            Kind::Known => {
                let ty = first.map(|&t| lies(input, t));
                ty.filter(|ty| targets.iter().all(|&t| lies(input, t) == *ty)).unwrap_or(Type::Prim(Prim::Void))
            }
        }
    }

    pub fn begin(self) -> &'static str {
        match self {
            Kind::Text => "the start of a string",
            Kind::Function => "the start of a function",
            Kind::Import => "the name of an import",
            Kind::Known => "something known",
        }
    }

    pub fn plural(self) -> &'static str {
        match self {
            Kind::Text => "strings",
            Kind::Function => "functions",
            Kind::Import => "imported names",
            Kind::Known => "known structures",
        }
    }
}

/// The type of what is known to begin at `target`, or none.
pub(super) fn lies(input: &Input, target: u64) -> Type {
    input.marks.innermost(target).filter(|m| m.range.start == target && known(&m.ty)).map_or(Type::Prim(Prim::Void), |m| m.ty.clone())
}

/// How likely it is here that a number lands on the beginning of one: at least what is usual, and
/// more where they lie close together. `targets` are places the numbers lead to.
pub fn density(input: &Input, kind: Kind, targets: &[u64]) -> f64 {
    const SAMPLES: u64 = 192;
    let (Some(&low), Some(&high)) = (targets.iter().min(), targets.iter().max()) else { return 1.0 };
    let span = high - low + 1;
    // Any fixed choice will do that has no rhythm of its own.
    let hits = (0..SAMPLES).filter(|k| begins(input, low + k.wrapping_mul(0x9E37_79B9_7F4A_7C15) % span, kind)).count();
    // Two more, as the sample is small.
    ((hits + 2) as f64 / SAMPLES as f64).clamp(kind.chance(), 0.9)
}

/// Bits of evidence in texts that lie one right behind the other, in the order of the numbers.
/// Tools write tables that way, and chance does not.
pub fn in_a_row(input: &Input, targets: &[u64]) -> f64 {
    let follows = |w: &&[u64]| {
        let b = input.env.snap.slice(w[0]..(w[0] + LONG as u64).min(input.env.snap.len()));
        w[1] > w[0] && ascii(&b).is_some_and(|n| w[1] == w[0] + n as u64 + 1)
    };
    targets.windows(2).filter(follows).count() as f64 * 3.0
}

/// How unlikely it is that chance alone makes `hits` of `of` numbers land, in bits.
pub fn surprise(hits: usize, of: usize, chance: f64) -> f64 {
    let share = hits as f64 / of.max(1) as f64;
    if share <= chance {
        return 0.0;
    }
    let part = |s: f64, c: f64| if s > 0.0 { s * (s / c).log2() } else { 0.0 };
    of as f64 * (part(share, chance) + part(1.0 - share, 1.0 - chance))
}

/// Shortest text that counts as one.
const SHORT: usize = 3;
/// How much of a text is looked at.
const LONG: usize = 256;

pub(super) fn printable(b: u8) -> bool {
    matches!(b, 0x20..=0x7E | b'\t' | b'\r' | b'\n')
}

/// Length of the ASCII text at the start of `b`, if it ends in time.
pub(super) fn ascii(b: &[u8]) -> Option<usize> {
    let n = b.iter().position(|&c| !printable(c))?;
    (n >= SHORT && b[n] == 0).then_some(n)
}

/// Whether a text begins at `offset` rather than going on there. Gives the size of a character.
pub fn text(input: &Input, offset: u64) -> Option<u8> {
    let snap = input.env.snap;
    if offset >= snap.len() {
        return None;
    }
    let from = offset.saturating_sub(2);
    let b = snap.slice(from..(offset + LONG as u64 * 2).min(snap.len()));
    let (before, b) = b.split_at((offset - from) as usize);
    if before.last().is_none_or(|&c| !printable(c)) && ascii(&b[..b.len().min(LONG)]).is_some() {
        return Some(1);
    }
    let unit = |c: &[u8]| c[1] == 0 && printable(c[0]);
    let n = b.chunks_exact(2).take_while(|c| unit(c)).count();
    let ended = b.get(n * 2..n * 2 + 2).is_some_and(|c| c == [0, 0]);
    (n >= SHORT && ended && !(before.len() == 2 && unit(before))).then_some(2)
}

/// Whether a byte or two at `offset` say how long the text behind them is.
pub fn counted(input: &Input, offset: u64) -> bool {
    let end = input.env.snap.len();
    let b = input.env.snap.slice(offset.min(end)..(offset + LONG as u64).min(end));
    (1..=2).any(|n| {
        let len = b.iter().take(n).rev().fold(0, |v, &c| v << 8 | c as usize);
        (SHORT..LONG).contains(&len) && b.get(n..n + len).is_some_and(|t| t.iter().all(|&c| printable(c)))
    })
}

/// Whether `offset` is the first byte of a function: one with a name or unwind data, or on 16 bytes
/// behind the filler that compilers put between functions.
pub fn function(input: &Input, offset: u64) -> bool {
    let (env, snap) = (&input.env, input.env.snap);
    let Some(image) = env.image else { return padded(&snap.slice(offset.saturating_sub(2)..(offset + 2).min(snap.len())), offset) };
    let Some(va) = image.offset_to_va(offset).filter(|&va| image.section_of(va).is_some_and(|s| s.exec)) else { return false };
    image.name_at(va).is_some() || padded(&snap.slice(offset.saturating_sub(2)..(offset + 2).min(snap.len())), va)
}

/// `b` has two bytes on either side of the place `va`.
pub(super) fn padded(b: &[u8], va: u64) -> bool {
    va & 15 == 0 && b.len() == 4 && matches!(b[1], 0xCC | 0x90) && !matches!(b[2], 0xCC | 0x90 | 0) || va & 15 == 0 && b.len() == 4 && b[0] != 0xC3 && b[1] == 0xC3 && b[2] != 0 && b[2] != 0xCC
}

/// Whether something of this kind begins at `offset`.
pub fn begins(input: &Input, offset: u64, kind: Kind) -> bool {
    match kind {
        Kind::Text => text(input, offset).is_some(),
        Kind::Function => function(input, offset),
        Kind::Import => offset.is_multiple_of(2) && {
            let end = input.env.snap.len();
            let b = input.env.snap.slice(offset.min(end)..(offset + 2 + LONG as u64).min(end));
            // The number is an index into the exports of a library, so its upper byte is small.
            b.len() > 2 && b[1] < 0x20 && (b[2].is_ascii_alphabetic() || matches!(b[2], b'_' | b'?')) && ascii(&b[2..]).is_some_and(|n| b[2..2 + n].iter().all(u8::is_ascii_graphic))
        },
        Kind::Known => input.marks.innermost(offset).is_some_and(|m| m.range.start == offset && known(&m.ty)),
    }
}

/// Whether `offset` may be where something of this kind begins, though it does not look like it:
/// linkers share the ends of texts, and small functions have neither name nor filler.
pub fn continues(input: &Input, offset: u64, kind: Kind) -> bool {
    match kind {
        Kind::Text => ascii(&input.env.snap.slice(offset..(offset + LONG as u64).min(input.env.snap.len()))).is_some(),
        Kind::Function => input.env.image.and_then(|i| i.section_at(offset)).is_some_and(|s| s.exec),
        _ => false,
    }
}

/// Whether bytes of this type say what they are, unlike plain numbers and text.
fn known(ty: &Type) -> bool {
    !matches!(ty, Type::Prim(_)) && !matches!(ty, Type::Array(t, _) if matches!(**t, Type::Prim(Prim::Char(_) | Prim::Hex(_))))
}
