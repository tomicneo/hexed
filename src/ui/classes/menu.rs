//! What can be done with a row and with a class, by the pointer.
use super::{model::Pane, rows::Row};
use crate::{re::types::Types, ui::doc::Action};
use eframe::egui::{Response, Ui};

/// The menu of a row.
pub(in crate::ui) fn row(_resp: &Response, _row: &Row, _s: &mut Pane, _types: &Types, _actions: &mut Vec<Action>) {}

/// What is in the menu of the class that is shown.
pub(in crate::ui) fn class(_ui: &mut Ui, _class: &str, _s: &mut Pane, _actions: &mut Vec<Action>) {}
