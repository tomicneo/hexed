//! The bytes behind the rows, read page by page and within a budget for each frame.
use crate::{
    core::buffer::Snapshot,
    dbg::{Memory, Region, moment::Moment},
    re::image::Image,
};
use eframe::egui::Context;
use std::{ops::Range, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Byte {
    Known(u8),
    Unreadable,
    /// Not kept of the moment that is shown.
    NotThen,
}

/// Where the bytes come from.
pub enum Source<'a> {
    Live(&'a Moment),
    Then(&'a Moment),
    File { snap: &'a Snapshot, image: Option<&'a Image> },
}

pub struct Pages {
    regions: Arc<[Region]>,
}

impl Default for Pages {
    fn default() -> Self {
        Self { regions: [].into() }
    }
}

impl Pages {
    /// Read what is wanted and not there yet, as far as one frame can afford.
    pub fn tick(&mut self, _ctx: &Context, _from: &Source, _wanted: &[Range<u64>]) {}
    /// Whether all of it is there.
    pub fn read(&self, _va: u64, _out: &mut [u8]) -> bool {
        false
    }
    pub fn bytes(&self, _va: u64, n: usize) -> Vec<Byte> {
        vec![Byte::Unreadable; n]
    }
    /// When any of these bytes changed last.
    pub fn changed(&self, _r: &Range<u64>) -> Option<f64> {
        None
    }
    /// Whether something was asked for that is not read yet.
    pub fn missing(&self) -> bool {
        false
    }
    /// The same as `Memory`, for `Eyes`. What is not there yet is noted and read in the next frame.
    pub fn eyes(&self) -> &(dyn Memory + '_) {
        self
    }
    /// The memory map as it is now, asked for at most once a second.
    pub fn regions(&self) -> &Arc<[Region]> {
        &self.regions
    }
}

impl Memory for Pages {
    fn read(&self, _va: u64, _out: &mut [u8]) -> usize {
        0
    }
}
