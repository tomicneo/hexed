// Tests inside the crate share `tests/common`, which names it from outside.
#[cfg(test)]
extern crate self as hexed;

pub mod ai;
pub mod core;
pub mod dbg;
pub mod presence;
pub mod re;
pub mod ui;
