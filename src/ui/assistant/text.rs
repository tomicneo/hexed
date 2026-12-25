//! What the assistant writes, as text with headings, lists and code. Addresses in it can be clicked.
use crate::ui::{
    theme::{self, *},
    widgets::*,
};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Id, Label, Rect, Sense, Stroke, Ui, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};
use std::{ops::Range, sync::Arc};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Style {
    Plain,
    Bold,
    Slanted,
    Code,
}

type Spans = Vec<(String, Style)>;

#[derive(PartialEq, Debug)]
enum Block {
    Heading(Spans),
    Text(Spans),
    /// With how deep it is, and its mark.
    Point(usize, String, Spans),
    Code(String),
    Line,
}

/// Bold, slanted and code within a line. Marks without an end are text.
fn spans(text: &str) -> Spans {
    let (mut out, mut plain, mut rest): (Spans, String, &str) = (vec![], String::new(), text);
    let mut before = ' ';
    while let Some(c) = rest.chars().next() {
        let marks: &[(&str, Style)] = &[("**", Style::Bold), ("`", Style::Code), ("*", Style::Slanted), ("_", Style::Slanted)];
        // Names in programs are full of underscores.
        let found = marks.iter().filter(|(m, _)| *m != "_" || !before.is_alphanumeric()).find_map(|(m, s)| {
            let inner = rest.strip_prefix(m)?;
            let end = inner.find(m).filter(|e| *e > 0)?;
            let body = &inner[..end];
            let tight = *s == Style::Code || !body.starts_with(' ') && !body.ends_with(' ') && (*m != "_" || !inner[end + 1..].starts_with(char::is_alphanumeric));
            tight.then(|| (body, *s, &inner[end + m.len()..]))
        });
        match found {
            Some((body, s, after)) => {
                if !plain.is_empty() {
                    out.push((std::mem::take(&mut plain), Style::Plain));
                }
                out.push((body.into(), s));
                (before, rest) = ('*', after);
            }
            None => {
                plain.push(c);
                (before, rest) = (c, &rest[c.len_utf8()..]);
            }
        }
    }
    if !plain.is_empty() {
        out.push((plain, Style::Plain));
    }
    out
}

fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = vec![];
    let mut lines = text.lines().peekable();
    let mut para = String::new();
    fn end(para: &mut String, out: &mut Vec<Block>) {
        if !para.is_empty() {
            out.push(Block::Text(spans(&std::mem::take(para))));
        }
    }
    while let Some(l) = lines.next() {
        let t = l.trim_start();
        let indent = l.len() - t.len();
        let number = t.find(['.', ')']).filter(|i| (1..4).contains(i) && t[..*i].bytes().all(|b| b.is_ascii_digit()) && t[i + 1..].starts_with(' '));
        if let Some(fence) = ["```", "~~~"].into_iter().find(|f| t.starts_with(f)) {
            end(&mut para, &mut out);
            let mut code = String::new();
            for l in lines.by_ref().take_while(|l| !l.trim_start().starts_with(fence)) {
                code.push_str(l.get(indent..).filter(|_| l[..indent.min(l.len())].trim().is_empty()).unwrap_or(l));
                code.push('\n');
            }
            code.truncate(code.trim_end().len());
            out.push(Block::Code(code));
        } else if t.is_empty() {
            end(&mut para, &mut out);
        } else if t.starts_with('#') && t.trim_start_matches('#').starts_with(' ') {
            end(&mut para, &mut out);
            out.push(Block::Heading(spans(t.trim_start_matches('#').trim())));
        } else if t.len() >= 3 && t.bytes().all(|b| b == b'-') {
            end(&mut para, &mut out);
            out.push(Block::Line);
        } else if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| t.strip_prefix(m)) {
            end(&mut para, &mut out);
            out.push(Block::Point(indent / 2, "•".into(), spans(rest)));
        } else if let Some(i) = number {
            end(&mut para, &mut out);
            out.push(Block::Point(indent / 2, t[..=i].into(), spans(t[i + 1..].trim())));
        } else if indent > 0 && para.is_empty() && let Some(Block::Point(_, _, s)) = out.last_mut() {
            // Goes on with the point above.
            s.push((" ".into(), Style::Plain));
            s.extend(spans(t));
        } else {
            if !para.is_empty() {
                para.push('\n');
            }
            para.push_str(t);
        }
    }
    end(&mut para, &mut out);
    out
}

/// Addresses in a text, by byte. Short numbers are mostly something else.
fn addresses(text: &str) -> Vec<(Range<usize>, u64)> {
    let mut out = vec![];
    let mut from = 0;
    while let Some(i) = text[from..].find("0x").map(|i| i + from) {
        let digits = text[i + 2..].bytes().take_while(u8::is_ascii_hexdigit).count();
        let end = i + 2 + digits;
        let whole = !text[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') && !text[end..].starts_with(|c: char| c.is_alphanumeric() || c == '_');
        if whole && (4..=16).contains(&digits) && let Ok(v) = u64::from_str_radix(&text[i + 2..end], 16) {
            out.push((i..end, v));
        }
        from = end;
    }
    out
}

/// One run of text that can be selected. Returns the address that was clicked.
fn run(ui: &mut Ui, s: &Spans, size: f32, color: Color32, heading: bool, plate: bool) -> Option<u64> {
    let mut job = LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    // By character, as a galley counts.
    let (mut links, mut at) = (vec![], 0);
    for (text, style) in s {
        let font: FontId = match style {
            _ if heading => theme::title(size),
            Style::Plain => theme::ui(size),
            Style::Bold => medium(size),
            Style::Slanted => theme::aside(size),
            Style::Code => mono(size - 0.5),
        };
        let format = |c: Color32| TextFormat {
            background: if *style == Style::Code && !plate { fade(HOVER(), 0.8) } else { Color32::TRANSPARENT },
            line_height: Some(size * 1.5),
            ..TextFormat::simple(font.clone(), c)
        };
        let mut from = 0;
        for (r, va) in addresses(text) {
            job.append(&text[from..r.start], 0.0, format(color));
            job.append(&text[r.clone()], 0.0, TextFormat { underline: Stroke::new(1.0, fade(LINK(), 0.45)), ..format(LINK()) });
            let start = at + text[..r.start].chars().count();
            links.push((start..start + r.len(), va));
            from = r.end;
        }
        job.append(&text[from..], 0.0, format(color));
        at += text.chars().count();
    }
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let resp = ui.add(Label::new(Arc::clone(&galley)).selectable(true).sense(Sense::click()));
    let under = resp.hover_pos().or(resp.interact_pointer_pos()).filter(|p| galley.rect.contains(*p - resp.rect.min.to_vec2()));
    let link = under.and_then(|p| {
        let c = galley.cursor_from_pos(p - resp.rect.min).index.0;
        links.iter().find(|l| l.0.contains(&c)).map(|l| l.1)
    });
    if link.is_some() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    link.filter(|_| resp.clicked())
}

/// Text on a plate, with a way to copy it. Returns the address that was clicked.
pub fn code(ui: &mut Ui, id: Id, text: &str, size: f32) -> Option<u64> {
    let under = ui.painter().add(egui::Shape::Noop);
    let r = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        run(ui, &vec![(text.into(), Style::Code)], size, mix(DIM(), TEXT(), 0.7), false, true)
    });
    let rect = r.response.rect;
    ui.painter().set(under, egui::Shape::rect_filled(rect, 8.0, fade(HOVER(), 0.7)));
    if ui.rect_contains_pointer(rect) {
        let b = Rect::from_min_size(pos2(rect.right() - 26.0, rect.top() + 3.0), vec2(23.0, 23.0));
        let resp = ui.interact(b, id, Sense::click());
        ui.painter().rect_filled(b, 6.0, RAISED());
        ui.painter().text(b.center(), Align2::CENTER_CENTER, ph::COPY, icon(13.0), if resp.hovered() { TEXT() } else { DIM() });
        if resp.on_hover_text("Copy").clicked() {
            ui.ctx().copy_text(text.into());
        }
    }
    r.inner
}

/// All of a text. Returns the address that was clicked.
pub fn show(ui: &mut Ui, id: Id, text: &str, color: Color32) -> Option<u64> {
    const SIZE: f32 = 13.0;
    let mut clicked = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    for (i, b) in blocks(text).iter().enumerate() {
        if i > 0 {
            ui.add_space(if matches!(b, Block::Point(..)) { 4.0 } else { 8.0 });
        }
        let hit = match b {
            Block::Heading(s) => run(ui, s, SIZE + 1.0, TEXT(), true, false),
            Block::Text(s) => run(ui, s, SIZE, color, false, false),
            Block::Point(depth, mark, s) => {
                let left = *depth as f32 * 14.0;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(left);
                    let (r, _) = ui.allocate_exact_size(vec2(if mark.len() > 3 { 24.0 } else { 18.0 }, SIZE * 1.5), Sense::hover());
                    ui.painter().text(r.left_center() + vec2(2.0, 0.0), Align2::LEFT_CENTER, mark, theme::ui(SIZE), FAINT());
                    ui.vertical(|ui| run(ui, s, SIZE, color, false, false)).inner
                })
                .inner
            }
            Block::Code(t) => code(ui, id.with(i), t, 12.5),
            Block::Line => {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), Sense::hover());
                ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1.0, LINE()));
                None
            }
        };
        clicked = clicked.or(hit);
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_within_a_line() {
        let s = |t: &str| spans(t).into_iter().map(|(t, s)| format!("{s:?}:{t}")).collect::<Vec<_>>().join("|");
        assert_eq!(s("a **b** `c*d*` *e*"), "Plain:a |Bold:b|Plain: |Code:c*d*|Plain: |Slanted:e");
        assert_eq!(s("snake_case_name and _this_"), "Plain:snake_case_name and |Slanted:this");
        assert_eq!(s("2 * 3 * 4, **open"), "Plain:2 * 3 * 4, **open");
        assert_eq!(s("``"), "Plain:``");
    }

    #[test]
    fn blocks_of_a_text() {
        let b = blocks("# Title\nOne\ntwo\n\n- a\n  goes on\n  - deep\n1. first\n---\n```c\n  int x;\n}\n```\nend");
        let kinds: Vec<_> = b.iter().map(|b| format!("{b:?}").split(['(', ' ']).next().unwrap().to_string()).collect();
        assert_eq!(kinds, ["Heading", "Text", "Point", "Point", "Point", "Line", "Code", "Text"]);
        assert!(matches!(&b[6], Block::Code(c) if c == "  int x;\n}"));
        assert!(matches!(&b[3], Block::Point(1, ..)));
        // While it is still being written there is no end yet.
        assert!(matches!(&blocks("```\nmov eax")[..], [Block::Code(c)] if c == "mov eax"));
        for odd in ["#", "```", "-", "1.", "    ü\n```ü\n ü", "\u{200B}"] {
            blocks(odd);
        }
    }

    #[test]
    fn addresses_can_be_clicked() {
        let a = |t: &str| addresses(t).into_iter().map(|a| a.1).collect::<Vec<_>>();
        assert_eq!(a("at 0x140001000, not 0x10, x0x1234 or 0x12345g; ü 0xFFFF"), [0x1_4000_1000, 0xFFFF]);
        assert!(a("0x").is_empty() && a("0x11112222333344445").is_empty());
    }
}
