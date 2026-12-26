//! Realtime heuristics: what the bytes under the cursor probably are, and what to do next.
//!
//! `live` answers for one position and must be fast enough to run on every cursor move.
//! `model` surveys the whole file once in the background.
mod code;
mod encoding;
mod layout;
mod rank;
mod resource;
mod survey;

pub use code::{Body, body, compares, debug_check};
pub use layout::plausible;

use super::{
    image::{Arch, Image},
    patch::Op,
    types::{Marks, Types},
};
use crate::core::{buffer::Snapshot, jobs::Token};
use std::{ops::Range, sync::Arc};

pub struct Input<'a> {
    pub snap: &'a Snapshot,
    pub image: Option<&'a Arc<Image>>,
    /// Absent until the background survey finishes.
    pub model: Option<&'a FileModel>,
    pub cursor: u64,
    pub selection: Option<Range<u64>>,
    pub little_endian: bool,
    pub arch: Arch,
    /// What is known to be where, with the types that say so.
    pub known: Option<(&'a Types, &'a Marks)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Suggestion {
    Goto(u64),
    Select(Range<u64>),
    /// Set the number of columns, to line records up.
    Columns(u16),
    /// Open the template panel with this source applied at `base`.
    Template { base: u64, source: String },
    /// Apply `op` with a repeating `key` over `range`, undoably.
    Decode { range: Range<u64>, op: Op, key: Vec<u8> },
    SetArch(Arch),
    Copy(String),
    /// Look closer by running the program.
    Probe(Probe),
}

/// What running the program could answer. Offered by insights and at a stop; `ui/offers.rs` carries
/// it out. Addresses are those of the document.
#[derive(Clone, Debug, PartialEq)]
pub enum Probe {
    /// Learn while it runs.
    Learn,
    /// Run until the program has unpacked itself.
    RunToNew,
    /// Log what goes into and comes out of a function.
    LogBoth(u64),
    /// Record the function at this address.
    Record(u64),
    /// Run to the end of a loop.
    RunPast(u64),
    /// Do not run this instruction.
    Skip(u64),
    CompareModule,
    /// Follow these bytes through the program.
    Input(Range<u64>),
}

#[derive(Clone, Debug)]
pub struct Insight {
    /// Stable identifier of the detector.
    pub id: &'static str,
    /// Short and specific, such as "24-byte records".
    pub title: String,
    /// The evidence, in one line.
    pub detail: String,
    pub range: Option<Range<u64>>,
    /// 0..=1, calibrated: 0.9 should be right nine times in ten.
    pub confidence: f32,
    /// Button label and what it does.
    pub action: Option<(String, Suggestion)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RegionKind {
    Code,
    Text,
    Pointers,
    Records,
    Padding,
    Compressed,
    Encrypted,
    Media,
    Data,
}

impl RegionKind {
    pub fn label(self) -> &'static str {
        ["Code", "Text", "Pointers", "Records", "Padding", "Compressed", "Encrypted", "Media", "Data"][self as usize]
    }
}

#[derive(Clone, Debug)]
pub struct Region {
    pub range: Range<u64>,
    pub kind: RegionKind,
    pub confidence: f32,
    /// Extra detail such as "x64" or "stride 24"; may be empty.
    pub label: String,
}

#[derive(Clone, Debug, Default)]
pub struct FileModel {
    /// Sorted, non-overlapping, covering the file.
    pub regions: Vec<Region>,
    /// Best guess for raw blobs without a recognised header.
    pub arch: Option<(Arch, f32)>,
    /// Observations about the file as a whole, best first.
    pub insights: Vec<Insight>,
}

impl FileModel {
    pub fn region_at(&self, offset: u64) -> Option<&Region> {
        let i = self.regions.partition_point(|r| r.range.end <= offset);
        self.regions.get(i).filter(|r| r.range.contains(&offset))
    }
}

/// Ranked insights for the cursor or selection, best first.
pub fn live(input: &Input) -> Vec<Insight> {
    rank::live(input)
}

pub fn model(snap: &Snapshot, image: Option<&Arc<Image>>, token: &Token) -> FileModel {
    rank::warm();
    survey::model(snap, image, token)
}
