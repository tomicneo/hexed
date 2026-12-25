//! Who writes or uses a field, counted without stopping the program.
use super::model::Pane;
use crate::ui::{
    app::App,
    doc::{Action, Doc},
    look::Look,
};
use crate::re::source::amend::At;
use eframe::egui::{Context, Rect, Ui};

/// A question that is open. Its breakpoints are `quiet`.
#[derive(Clone, PartialEq, Debug)]
pub struct Asked {
    pub class: String,
    pub at: At,
    /// Only who writes it.
    pub write: bool,
}

/// Ask it of the focused field.
pub(super) fn ask(app: &mut App, ctx: &Context, _write: bool) {
    app.say(ctx, "Not there yet", true);
}

/// The strip below the class. Returns its height.
pub(in crate::ui) fn strip(_ui: &mut Ui, _rect: Rect, _s: &mut Pane, _look: &Look, _doc: &Doc, _actions: &mut Vec<Action>) -> f32 {
    0.0
}

/// Once a frame: take away what no open question needs any more.
pub(super) fn tend(_app: &mut App, _ctx: &Context) {}
