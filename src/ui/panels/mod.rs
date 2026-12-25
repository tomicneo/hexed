//! The left side panels.
use super::{
    doc::{Action, Doc},
    look::Look,
    settings::Settings,
    widgets::ph,
};
use eframe::egui::Ui;
use serde::{Deserialize, Serialize};

pub(super) mod common;
pub mod insights;
pub mod marks;
pub mod search;
pub mod stats;
pub mod strings;
pub mod structure;
pub mod symbols;
pub mod template;
pub mod types;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
pub enum Panel {
    Structure,
    Symbols,
    Strings,
    Search,
    Marks,
    Template,
    Stats,
    Insights,
}

impl Panel {
    pub const ALL: [Panel; 8] = [Panel::Structure, Panel::Symbols, Panel::Strings, Panel::Search, Panel::Marks, Panel::Template, Panel::Stats, Panel::Insights];

    pub fn label(self) -> &'static str {
        ["Structure", "Symbols", "Strings", "Search", "Bookmarks and patches", "Types", "Statistics", "Insights"][self as usize]
    }
    pub fn icon(self) -> &'static str {
        [ph::TREE_STRUCTURE, ph::FUNCTION, ph::QUOTES, ph::MAGNIFYING_GLASS, ph::BOOKMARK_SIMPLE, ph::BRACKETS_CURLY, ph::CHART_BAR, ph::SPARKLE][self as usize]
    }
}

/// Fill `ui` with the panel's content, below its title.
pub fn show(ui: &mut Ui, panel: Panel, doc: &mut Doc, look: &Look, settings: &mut Settings, actions: &mut Vec<Action>) {
    match panel {
        Panel::Structure => structure::show(ui, doc, settings, actions),
        Panel::Symbols => symbols::show(ui, doc, look, settings, actions),
        Panel::Strings => strings::show(ui, doc, look, settings, actions),
        Panel::Search => search::show(ui, doc, look, settings, actions),
        Panel::Marks => marks::show(ui, doc, look, settings, actions),
        Panel::Template => types::show(ui, doc, look, settings, actions),
        Panel::Stats => stats::show(ui, doc, settings, actions),
        Panel::Insights => insights::show(ui, doc, look, settings, actions),
    }
}
