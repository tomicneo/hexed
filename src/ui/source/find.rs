//! Looking for words in a text, in a row above it. The same for source and pseudocode.
use super::{pane, text::Eye};
use crate::{
    re::source::Text,
    ui::{
        app::App,
        theme::*,
        widgets::*,
    },
};
use eframe::egui::{self, Align, Align2, Context, Id, Key, Layout, TextEdit, Ui};
use std::ops::Range;

pub(super) struct Find {
    pub text: String,
    /// Its field is to have the keyboard.
    pub focus: bool,
}

/// Look for what is selected on one line, or else for the words from the last time.
pub(super) fn open(find: &mut Option<Find>, eye: &Eye, text: &Text) {
    let word = eye.selection().filter(|r| r.start.0 == r.end.0).map(|_| eye.copied(text));
    let old = find.take().map(|f| f.text);
    *find = Some(Find { text: word.or(old).unwrap_or_default(), focus: true });
}

/// Where the words that are looked for stand on a line, whatever their case.
pub(super) fn found(text: &Text, words: &str, line: u32) -> Vec<Range<u32>> {
    let words = words.to_ascii_lowercase();
    if words.is_empty() {
        return vec![];
    }
    text.line(line).to_ascii_lowercase().match_indices(&words).map(|(i, w)| i as u32..(i + w.len()) as u32).collect()
}

/// All of them, and which one the caret is at.
fn count(text: &Text, words: &str, caret: (u32, u32)) -> (Option<usize>, usize) {
    let all = places(text, words);
    (all.iter().position(|p| *p == caret), all.len())
}

fn places(text: &Text, words: &str) -> Vec<(u32, u32)> {
    if words.is_empty() {
        return vec![];
    }
    (1..=text.count()).flat_map(|n| found(text, words, n).into_iter().map(move |r| (n, r.start))).collect()
}

/// To the next one, or the one before. Behind the last one the first one follows.
pub(super) fn go_on(app: &mut App, ctx: &Context, find: &Option<Find>, eye: &mut Eye, text: &Text, next: bool) {
    let Some(f) = find else { return };
    let all = places(text, &f.text);
    let caret = eye.caret;
    let to = if next { all.iter().find(|p| **p > caret).or(all.first()) } else { all.iter().rfind(|p| **p < caret).or(all.last()) };
    match to {
        Some(to) => eye.step(*to, false),
        None if !f.text.is_empty() => app.say(ctx, format!("{} is not in this text", f.text), false),
        None => {}
    }
}

/// The row to look for words in. `id` is what has the keyboard in the text.
pub(super) fn row(app: &mut App, ui: &mut Ui, id: Id, find: &mut Option<Find>, eye: &mut Eye, text: &Text, hint: &str) {
    let Some(f) = find else { return };
    let field = id.with("find");
    let mut row = pane::strip(ui);
    row.spacing_mut().item_spacing.x = 4.0;
    row.label(egui::RichText::new(ph::MAGNIFYING_GLASS).font(icon(12.0)).color(FAINT()));
    let (at, all) = count(text, &f.text, eye.caret);
    let said = match (at, all) {
        _ if f.text.is_empty() => String::new(),
        (_, 0) => "none".into(),
        (Some(n), all) => format!("{} of {all}", n + 1),
        (None, all) => all.to_string(),
    };
    let mut close = false;
    let resp = row.with_layout(Layout::right_to_left(Align::Center), |ui| {
        close = icon_button(ui, ph::X, "Close", 20.0).clicked();
        ui.label(egui::RichText::new(said).font(mono(11.0)).color(FAINT()));
        let width = ui.available_width();
        ui.add(TextEdit::singleline(&mut f.text).id(field).font(mono(12.0)).text_color(TEXT()).hint_text(hint).frame(egui::Frame::NONE).align(Align2::LEFT_CENTER).desired_width(width))
    }).inner;
    if std::mem::take(&mut f.focus) {
        resp.request_focus();
    }
    let enter = submitted(ui, &resp);
    let ctx = ui.ctx().clone();
    if enter {
        go_on(app, &ctx, find, eye, text, !ui.input(|i| i.modifiers.shift));
        resp.request_focus();
    } else if resp.changed() {
        // The first one from where one is, which is not left while it still fits.
        eye.caret.1 = eye.caret.1.saturating_sub(1);
        go_on(app, &ctx, find, eye, text, true);
    }
    if close || resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
        *find = None;
        ui.memory_mut(|m| m.request_focus(id));
    }
}
