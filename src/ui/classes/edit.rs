//! The fields that open in a row: for names, values, types and comments.
use super::{
    model::{Cell, Pane, Pinned},
    rows::Row,
};
use crate::{
    re::types::Types,
    ui::{app::App, doc::Action},
};
use eframe::egui::{Context, Rect, Ui};

/// What is being typed, and where.
#[derive(Clone, PartialEq, Debug)]
pub struct Editing {
    pub cell: Cell,
    pub text: String,
    /// What a value is written to, fixed when the field was opened.
    pub pinned: Option<Pinned>,
}

/// Draws the open field of this cell. Returns whether it is still open.
pub(in crate::ui) fn cell(_ui: &mut Ui, _rect: Rect, _row: &Row, _s: &mut Pane, _types: &Types, _actions: &mut Vec<Action>) -> bool {
    false
}

/// Once a frame, such as to see whether what was written is there.
pub(super) fn tend(_app: &mut App, _ctx: &Context) {}
