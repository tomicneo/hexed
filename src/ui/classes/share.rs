//! Classes from and for other programs, with a dialog for each way.
use crate::ui::{app::App, doc::Action};
use eframe::egui::Context;
use std::path::Path;

pub enum Dialog {
    Import,
    Export,
}

/// Draw the dialog that is open.
pub(super) fn show(app: &mut App, _ctx: &Context, _actions: &mut Vec<Action>) {
    // There is nothing to draw yet, and an open one takes all keys.
    app.classes.share = None;
}

pub(super) fn import(app: &mut App, ctx: &Context, _path: &Path) {
    app.say(ctx, "Not there yet", true);
}

pub(super) fn export(app: &mut App, ctx: &Context) {
    app.say(ctx, "Not there yet", true);
}
