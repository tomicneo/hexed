//! What someone had arranged in the version before there were panes, which could show or hide a side
//! panel, the inspector, the file map and the debugger, and move three seams.
use super::{
    Arrangements, Kind, Layout, Stay, View,
    tree::{Node, sane},
};
use crate::ui::panels::Panel;
use serde::Deserialize;

/// The part of those settings that said so.
#[derive(Deserialize)]
#[serde(default)]
pub struct Before {
    panel: Option<Panel>,
    dock: bool,
    panel_width: f32,
    dock_width: f32,
    minimap: bool,
    debug_panel: bool,
    debug_height: Option<f32>,
}

impl Default for Before {
    fn default() -> Self {
        Self { panel: Some(Panel::Structure), dock: true, panel_width: 292.0, dock_width: 344.0, minimap: true, debug_panel: true, debug_height: None }
    }
}

impl From<Before> for Arrangements {
    fn from(b: Before) -> Self {
        let mut l = Layout::default();
        for p in l.panes_mut() {
            let shut = match p.view.kind() {
                Kind::Side => b.panel.is_none_or(|side| View::from(side) != p.view),
                Kind::Detail => !b.dock || matches!(p.view, View::Source | View::Pseudo | View::Assistant | View::Classes),
                Kind::Debug => !b.debug_panel,
                Kind::Bytes => p.view == View::Map && !b.minimap,
            };
            p.stay = if shut { Stay::Shut } else { Stay::Here };
        }
        if let Some(p) = b.panel {
            l.show(p.into());
        }
        let clamped = |v: f32, lo: f32, hi: f32| sane(v).clamp(lo, hi);
        let mut sizes = vec![(View::Structure, false, clamped(b.panel_width, 240.0, 520.0)), (View::Inspector, false, clamped(b.dock_width, 280.0, 600.0))];
        sizes.extend(b.debug_height.map(|h| (View::Registers, true, clamped(h, 120.0, 2000.0))));
        for (view, down, size) in sizes {
            resize(&mut l.main, view, down, size);
        }
        Self { normal: l, ..Default::default() }
    }
}

/// Set the size of the outermost part along an axis that has this view in it and not the bytes.
fn resize(n: &mut Node, view: View, down: bool, size: f32) {
    let Node::Split { down: d, parts } = n else { return };
    let has = |n: &Node, v: View| n.groups().iter().any(|g| g.panes.iter().any(|p| p.view == v));
    let Some(part) = parts.iter_mut().find(|p| has(&p.node, view)) else { return };
    if *d == down && !has(&part.node, View::Bytes) {
        part.size = size;
    } else {
        resize(&mut part.node, view, down, size);
    }
}
