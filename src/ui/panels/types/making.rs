//! A type that is made from how an object is used. It is shown in place of the text of the user's types.
use super::{super::{common::*, template}, links};
use crate::{
    re::types::{Env, read},
    ui::{
        doc::{Action, Doc},
        look::Look,
        panes::{self, View as Pane},
        shape_ui,
        theme::{self, *},
        widgets::*,
    },
};
use eframe::egui::{Align, Layout, Sense, Ui, UiBuilder, pos2, vec2};

pub(super) const TITLE: &str = "New type from its use";

/// A type made from how an object is used, to be looked over and changed before it is kept.
pub(super) fn show(ui: &mut Ui, doc: &mut Doc, look: &Look, actions: &mut Vec<Action>) {
    let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    text_at(ui, pos2(bar.left() + PAD, bar.center().y), TITLE, theme::ui(12.5), DIM(), bar.width() - PAD - 32.0);
    let mut right = ui.new_child(UiBuilder::new().max_rect(bar).layout(Layout::right_to_left(Align::Center)));
    if icon_button(&mut right, ph::X, if doc.narrow.pending() { "Drop this type" } else { "Back to your types" }, 26.0).clicked() {
        doc.narrow.drop_object();
        return;
    }
    let busy = doc.narrow.learning.is_some() || shape_ui::keeping(doc);
    activity(ui, busy.then_some(None));
    let Some(mut o) = doc.narrow.object.take() else {
        if !busy {
            empty(ui, ph::SHAPES, "Nothing here is used as a structure", "Put the cursor on an instruction that reaches an object, on the start of a function that gets one, or on the object itself.");
        }
        return;
    };
    note(ui, &o.from(), FAINT());
    let before = doc.know.clone();
    let (known, name) = o.read(&before.types);
    let error = name.as_ref().err().cloned().unwrap_or_default();
    let (line, message) = template::located(&error);
    template::editor(ui, panes::id(("type-from-use", doc.id)), &mut o.text, "New type from its use", "", line, !error.is_empty());
    if !error.is_empty() {
        note(ui, &line.map_or_else(|| capital(message), |n| format!("Line {n}: {message}")), ERROR());
    }
    let taken = name.as_ref().is_ok_and(|n| before.types.get(n).is_some()) && !shape_ui::keeping(doc);
    if taken {
        note(ui, "There is a type of this name. Choose another.", WARN());
    }
    let ready = name.is_ok() && !taken && !busy;
    let (mut keep, mut kin) = (false, false);
    links(ui, |ui| {
        keep = ui.add_enabled_ui(ready, |ui| link(ui, "Keep this type", true).on_hover_text("Add it to your types, and name its fields in the code")).inner.clicked();
        kin = shape_ui::has_kin(&o, look) && link(ui, "Others like this", false).on_hover_text("Find objects with the same table of functions, or blocks of the same size").clicked();
    });
    for text in o.unsure.iter().take(3) {
        note(ui, text, FAINT());
    }
    if o.unsure.len() > 3 {
        let rest = &o.unsure[3..];
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
        text_at(ui, pos2(rect.left() + PAD, rect.center().y), &format!("{} more it is not sure about", rest.len()), theme::ui(12.0), FAINT(), rect.width());
        resp.on_hover_text(rest.join("\n"));
    }
    if let Some(m) = name.as_ref().ok().and_then(|n| o.mark(doc, n, &known)) {
        ui.add_space(4.0);
        hline(ui);
        ui.add_space(4.0);
        let env = Env { snap: doc.buffer.view(), types: &known, image: doc.image.as_deref(), big_endian: false };
        let root = read::node(&env, "", &m.ty, m.range.start);
        super::tree(ui, doc, panes::id(("type-from-use-tree", doc.id)), &root.children, Some(&m), false, actions);
    }
    doc.narrow.object = Some(o);
    if let (true, Ok(name)) = (keep, &name) {
        actions.extend(shape_ui::keep(doc, name));
        ui.ctx().request_repaint();
    }
    if kin {
        // It stays here until it is kept or dropped.
        shape_ui::alike(ui.ctx(), doc, look);
        actions.push(Action::Reveal(Pane::Search));
        ui.ctx().request_repaint();
    }
}
