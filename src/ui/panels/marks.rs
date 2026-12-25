//! Bookmarks, and every byte that differs from the original file.
use super::common::*;
use crate::{
    core::buffer::Patch,
    ui::{
        commands::{Cmd, keys_for},
        doc::{Action, Doc},
        look::Look,
        settings::Settings,
        panes,
        theme::{self, *},
        themes::Mark,
        widgets::*,
    },
};
use eframe::egui::{self, Key, Margin, TextEdit, Ui, pos2, vec2};
use std::sync::Arc;

const PATCH_LIMIT: usize = 50_000;

pub fn show(ui: &mut Ui, doc: &mut Doc, _look: &Look, _settings: &mut Settings, actions: &mut Vec<Action>) {
    let key = panes::id(("patches", doc.id));
    let cached = ui.data(|d| d.get_temp::<(u64, Arc<Vec<Patch>>)>(key)).filter(|c| c.0 == doc.buffer.generation);
    let patches = match cached {
        Some(c) => c.1,
        None => {
            let p = Arc::new(doc.buffer.view().patches(PATCH_LIMIT));
            ui.data_mut(|d| d.insert_temp(key, (doc.buffer.generation, p.clone())));
            p
        }
    };
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        bookmarks(ui, doc, actions);
        patch_list(ui, doc, &patches, actions);
        ui.add_space(16.0);
    });
}

/// Icons at the right of a row, shown while the pointer is over it.
fn row_tools(ui: &mut Ui, rect: egui::Rect, tools: impl FnOnce(&mut Ui)) -> f32 {
    if !ui.rect_contains_pointer(rect) {
        return rect.right() - PAD;
    }
    let mut c = ui.new_child(egui::UiBuilder::new().id_salt("tools").max_rect(rect.shrink2(vec2(4.0, 0.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
    c.spacing_mut().item_spacing.x = 0.0;
    tools(&mut c);
    c.min_rect().left() - 4.0
}

fn bookmarks(ui: &mut Ui, doc: &mut Doc, actions: &mut Vec<Action>) {
    heading(ui, "Bookmarks", |ui| {
        if link(ui, "Add", false).clicked() {
            actions.push(Action::Run(Cmd::Bookmark));
        }
    });
    if doc.bookmarks.is_empty() {
        note(ui, &format!("Select bytes and press {} to keep your place here.", keys_for(Cmd::Bookmark)), FAINT());
        return;
    }
    let edit_key = panes::id(("bookmark-edit", doc.id));
    let mut editing: Option<(usize, String)> = ui.data(|d| d.get_temp(edit_key)).filter(|e: &(usize, String)| e.0 < doc.bookmarks.len());
    let mut delete = None;
    let cursor = doc.view.cursor;
    let view = &mut doc.view;
    let marks = &mut doc.bookmarks;
    inline_rows(ui, "bookmarks", 28.0, marks.len(), |ui, i| {
        let b = &mut marks[i];
        let r = b.start..b.end;
        if let Some((_, text)) = editing.as_mut().filter(|e| e.0 == i) {
            let id = panes::id("bookmark-name");
            let rect = ui.max_rect();
            accent_outline(ui.painter(), rect.shrink(1.0), 6.0, 1.0, BG());
            let inner = rect.shrink2(vec2(PAD + 14.0, 5.0));
            let resp = ui.put(inner, TextEdit::singleline(text).id(id).font(theme::ui(12.5)).text_color(TEXT()).frame(egui::Frame::NONE).margin(Margin::ZERO).desired_width(inner.width()));
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                editing = None;
            } else if resp.lost_focus() {
                if !text.trim().is_empty() {
                    b.name = text.trim().into();
                }
                editing = None;
            } else if !resp.has_focus() {
                resp.request_focus();
            }
            return;
        }
        let (rect, resp) = named_row(ui, 28.0, r.contains(&cursor), &b.name);
        let y = rect.center().y;
        world().mark(ui.painter(), pos2(rect.left() + PAD + 3.0, y), Mark::Bookmark);
        let edge = row_tools(ui, rect, |ui| {
            if icon_button(ui, ph::TRASH, "Delete bookmark", 24.0).clicked() {
                delete = Some(i);
            }
            if icon_button(ui, ph::PENCIL_SIMPLE, "Rename bookmark", 24.0).clicked() {
                editing = Some((i, b.name.clone()));
            }
        });
        let edge = text_right(ui, pos2(edge, y), &format!("{:X}", b.start), mono(11.0), FAINT());
        text_at(ui, pos2(rect.left() + PAD + 14.0, y), &b.name, theme::ui(12.5), TEXT(), edge - rect.left() - 32.0);
        span(&resp, r.clone(), view);
        if resp.double_clicked() {
            editing = Some((i, b.name.clone()));
        } else if resp.clicked() {
            actions.push(if r.end - r.start > 1 { Action::Select(r) } else { Action::Goto(r.start) });
        }
    });
    if let Some(i) = delete {
        doc.bookmarks.remove(i);
        editing = None;
    }
    ui.data_mut(|d| match editing {
        Some(e) => {
            d.insert_temp(edit_key, e);
        }
        None => d.remove::<(usize, String)>(edit_key),
    });
}

fn patch_list(ui: &mut Ui, doc: &mut Doc, patches: &[Patch], actions: &mut Vec<Action>) {
    ui.add_space(4.0);
    heading(ui, "Patches", |ui| {
        if !patches.is_empty() && link(ui, "Copy list", false).clicked() {
            actions.push(Action::Run(Cmd::ExportPatches));
        }
    });
    if patches.is_empty() {
        note(ui, "Bytes you change are listed here, beside what they were.", FAINT());
        return;
    }
    let bytes: u64 = patches.iter().map(|p| p.new.len() as u64).sum();
    let more = if patches.len() == PATCH_LIMIT { "First " } else { "" };
    note(ui, &format!("{more}{} in {}", plural(bytes, "byte", "bytes"), plural(patches.len() as u64, "place", "places")), DIM());
    let resized = patches.iter().any(|p| p.old.len() != p.new.len());
    if resized {
        note(ui, "The file changed length, so original bytes no longer line up. Use undo to go back.", FAINT());
    }
    ui.add_space(4.0);
    let view = &mut doc.view;
    inline_rows(ui, "patches", 40.0, patches.len(), |ui, i| {
        let p = &patches[i];
        let r = p.offset..p.offset + p.new.len() as u64;
        let (rect, resp) = named_row(ui, 40.0, r.contains(&view.cursor), &format!("Patch at {:X}", p.offset));
        let (l, a, b) = (rect.left() + PAD, rect.top() + 13.0, rect.top() + 28.0);
        let edge = row_tools(ui, rect, |ui| {
            if p.old.len() == p.new.len() && icon_button(ui, ph::CLOCK_COUNTER_CLOCKWISE, "Revert patch", 26.0).clicked() {
                actions.push(Action::Write(p.offset, p.old.clone(), "Patch reverted"));
            }
        });
        let x = text_at(ui, pos2(l, a), &format!("{:X}", p.offset), mono(11.0), DIM(), 100.0) + 10.0;
        text_at(ui, pos2(x, a), &plural(p.new.len() as u64, "byte", "bytes"), theme::ui(11.0), FAINT(), edge - x);
        // Old and new share the line equally, so a long patch shows the start of both.
        let half = (edge - l - 20.0) / 2.0;
        let mut x = l;
        if !p.old.is_empty() {
            x = text_at(ui, pos2(x, b), &hex_fit(ui, &p.old, half), mono(12.0), FAINT(), half) + 6.0;
            ui.painter().text(pos2(x, b), egui::Align2::LEFT_CENTER, ph::ARROW_RIGHT, icon(10.0), FAINT());
            x += 15.0;
        }
        text_at(ui, pos2(x, b), &hex_fit(ui, &p.new, edge - x), mono(12.0), EDIT(), edge - x);
        span(&resp, r.clone(), view);
        if resp.clicked() {
            actions.push(if p.new.len() > 1 { Action::Select(r) } else { Action::Goto(p.offset) });
        }
    });
}
