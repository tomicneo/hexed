//! Draws the pane: tabs, the head, the rows and the foot.
use super::{home, model::Pane, subject};
use crate::ui::{app::App, debug::panel, doc::Action};
use eframe::egui::{Context, Rect, Ui};

/// Only reads the app. What is to change goes into `actions`.
pub(in crate::ui) fn show(app: &App, ui: &mut Ui, rect: Rect, s: &mut Pane, _actions: &mut Vec<Action>) {
    s.entered = false;
    let objects = subject(app).and_then(|id| home(app, id)).and_then(|h| app.project_at(&h)).map_or(0, |p| p.objects.len());
    if objects == 0 {
        panel::quiet(ui, rect, "No class yet", "Type an address, or choose Open as a class in the bytes");
    }
}

/// The pane has got the keyboard: the row that had it last, else the first one, else the address.
pub(in crate::ui) fn enter(app: &mut App, _ctx: &Context) {
    app.classes.pane.entered = true;
}
