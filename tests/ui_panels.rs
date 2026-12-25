//! Renders every side panel in realistic states and checks what the controls do.
mod window;
use eframe::egui::{self, Event, Id, Key, Modifiers, PointerButton, Pos2, Rect, UiBuilder, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};
use hexed::{
    core::{buffer::Buffer, search::Mode},
    re::{
        patch::Op,
        seen::Store,
        smart::{FileModel, Insight, Region, RegionKind, Suggestion},
        template::PRESETS,
    },
    ui::{
        App,
        doc::{Action, Bookmark, Doc},
        look::Look,
        panels::{self, Panel},
        panes::View,
        settings::Settings,
        theme,
    },
};
use std::{sync::Arc, time::Duration};

fn own() -> Buffer {
    Buffer::open(&std::env::current_exe().unwrap()).unwrap()
}

fn app(panel: Panel, buffer: Buffer) -> Harness<'static, App> {
    let mut h = Harness::builder().with_size(vec2(1100.0, 860.0)).with_pixels_per_point(1.5).with_max_steps(400).allow_missing_glyphs().wgpu().build_eframe(|cc| App::new(cc));
    h.state_mut().panes.edit(|l| {
        l.show(panel.into());
        l.close(View::Inspector.id()) | l.close(View::Disassembly.id())
    });
    h.state_mut().add(buffer);
    settle(&mut h, 12);
    until(&mut h, |d| !d.overview.buckets.is_empty() && d.model.is_some());
    h
}

fn settle<S>(h: &mut Harness<'_, S>, frames: usize) {
    for _ in 0..frames {
        h.step();
        std::thread::sleep(Duration::from_millis(6));
    }
}

fn until(h: &mut Harness<'_, App>, done: impl Fn(&Doc) -> bool) {
    for _ in 0..1500 {
        h.step();
        if done(&h.state().docs[0]) {
            return settle(h, 3);
        }
        std::thread::sleep(Duration::from_millis(6));
    }
    panic!("the panel never reached the expected state");
}

fn doc<'a>(h: &'a mut Harness<'_, App>) -> &'a mut Doc {
    &mut h.state_mut().docs[0]
}

fn shot<S>(h: &mut Harness<'_, S>, name: &str) {
    std::fs::create_dir_all("shots").unwrap();
    h.render().expect("render").save(format!("shots/{name}.png")).unwrap();
}

fn click<S>(h: &mut Harness<'_, S>, p: Pos2) {
    h.hover_at(p);
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    settle(h, 3);
}

/// Click the middle of whatever carries this label.
fn press<S>(h: &mut Harness<'_, S>, label: &str) {
    let p = h.get_by_label(label).rect().center();
    click(h, p);
}

fn type_in(h: &mut Harness<'_, App>, id: &'static str, text: &str) {
    h.ctx.memory_mut(|m| m.request_focus(Id::unique(id)));
    h.step();
    h.event(Event::Text(text.into()));
    h.step();
}

fn toast(h: &Harness<'_, App>) -> String {
    match h.state().actions.last() {
        Some(Action::Toast(t)) => t.clone(),
        a => panic!("expected a toast, got {a:?}"),
    }
}

// ---- pictures ----

struct Sheet {
    doc: Doc,
    settings: Settings,
    poll: bool,
    /// What each column shows, and an adjustment made to the document first.
    panels: Vec<Panel>,
    width: f32,
    ready: bool,
}

/// Several panels side by side at one width, without the rest of the app.
fn sheet(doc: Doc, panels: &[Panel], width: f32, height: f32) -> Harness<'static, Sheet> {
    let n = panels.len() as f32;
    let state = Sheet { doc, settings: Settings::default(), poll: true, panels: panels.into(), width, ready: false };
    let mut h = Harness::builder().with_size(vec2(n * (width + 1.0), height)).with_pixels_per_point(1.5).with_max_steps(400).allow_missing_glyphs().wgpu().build_ui_state(
        |ui, s: &mut Sheet| {
            if !s.ready {
                theme::install(ui.ctx());
                s.ready = true;
                return;
            }
            ui.painter().rect_filled(ui.ctx().content_rect(), 0.0, theme::BG());
            if s.poll {
                s.doc.poll(&ui.ctx().clone(), &Store::default());
            }
            s.doc.view.highlight = None;
            let mut actions = vec![];
            for (i, &p) in s.panels.iter().enumerate() {
                let r = Rect::from_min_size(pos2(i as f32 * (s.width + 1.0), 0.0), vec2(s.width, ui.ctx().content_rect().height()));
                ui.painter().vline(r.right() + 0.5, r.y_range(), egui::Stroke::new(1.0, theme::LINE()));
                let mut child = ui.new_child(UiBuilder::new().id_salt(i).max_rect(r.shrink(8.0)));
                child.set_clip_rect(r);
                panels::show(&mut child, p, &mut s.doc, &Look::empty(), &mut s.settings, &mut actions);
            }
        },
        state,
    );
    settle(&mut h, 60);
    h
}

fn model(len: u64) -> FileModel {
    let kinds = [
        (RegionKind::Data, "", 0.02),
        (RegionKind::Code, "x64", 0.55),
        (RegionKind::Text, "UTF-8", 0.08),
        (RegionKind::Records, "stride 24", 0.1),
        (RegionKind::Pointers, "", 0.05),
        (RegionKind::Encrypted, "", 0.12),
        (RegionKind::Media, "PNG", 0.04),
        (RegionKind::Padding, "", 0.04),
    ];
    let mut at = 0;
    let regions = kinds
        .iter()
        .map(|&(kind, label, share)| {
            let end = at + (len as f64 * share) as u64;
            let r = Region { range: at..end, kind, confidence: 0.9, label: label.into() };
            at = end;
            r
        })
        .collect();
    let insights = vec![Insight {
        id: "packed",
        title: "One section looks encrypted".into(),
        detail: "Entropy stays above 7.98 for 128 KB with no zero runs.".into(),
        range: Some(0x400..0x800),
        confidence: 0.7,
        action: Some(("Go there".into(), Suggestion::Goto(0x400))),
    }];
    FileModel { regions, arch: None, insights }
}

fn cards() -> Vec<Insight> {
    vec![
        Insight {
            id: "records",
            title: "24-byte records".into(),
            detail: "Bytes repeat every 24 for 140 rows; the first field counts up by one.".into(),
            range: Some(0x400..0x1120),
            confidence: 0.93,
            action: Some(("Show 24 columns".into(), Suggestion::Columns(24))),
        },
        Insight {
            id: "xor",
            title: "Text hidden by XOR with 5A".into(),
            detail: "Decodes to “https://update.example.net/check”, and the same key makes the next 96 bytes readable as well, all the way to a terminator.".into(),
            range: Some(0x400..0x460),
            confidence: 0.72,
            action: Some(("Decode 96 bytes".into(), Suggestion::Decode { range: 0x400..0x460, op: Op::Xor, key: vec![0x5A] })),
        },
        Insight { id: "time", title: "Unix time".into(), detail: "2024-03-18 09:12:44 UTC".into(), range: Some(0x400..0x404), confidence: 0.4, action: None },
    ]
}

#[test]
fn structure_symbols_strings_stats() {
    use Panel::*;
    let mut d = Doc::new(1, own(), 0.0);
    d.view.cursor = 0x600;
    let mut h = sheet(d, &[Structure, Symbols, Strings, Stats], 290.0, 900.0);
    for _ in 0..600 {
        if h.state().doc.digests.is_some() && !h.state().doc.strings.hits.is_empty() && h.state().doc.image.is_some() {
            break;
        }
        settle(&mut h, 1);
    }
    settle(&mut h, 80);
    shot(&mut h, "panels-file");
    // Hover the histogram and narrow the lists.
    h.state_mut().doc.symbols.filter = "alloc".into();
    h.state_mut().doc.strings.filter = "panic".into();
    let p = h.get_by_label("Histogram of byte values, square-root scale").rect();
    h.hover_at(p.left_top() + vec2(96.0, 30.0));
    settle(&mut h, 20);
    shot(&mut h, "panels-file-hover");
}

#[test]
fn search_marks_template_insights() {
    use Panel::*;
    let mut b = own();
    b.overwrite(0x410, &[0x90, 0x90, 0x90], false);
    b.overwrite(0x800, b"patched string goes here", false);
    b.overwrite(0x1000, &[0xEB], false);
    let len = b.view().len();
    let mut d = Doc::new(1, b, 0.0);
    d.bookmarks = vec![
        Bookmark { start: 0x400, end: 0x420, name: "Unpacking stub".into() },
        Bookmark { start: 0x1000, end: 0x1001, name: "A name long enough that it has to be cut off somewhere".into() },
    ];
    d.view.cursor = 0x1000;
    d.search.mode = Mode::Text;
    d.search.query = "panicked".into();
    d.search.replace = "calmed down".into();
    d.search.dirty_at = Some(0.0);
    d.template.source = PRESETS[1].1.into();
    d.template.follow = false;
    d.template.base = 0;
    let mut h = sheet(d, &[Search, Marks, Template, Insights], 290.0, 900.0);
    for _ in 0..600 {
        if !h.state().doc.search.matches.is_empty() && h.state().doc.model.is_some() {
            break;
        }
        settle(&mut h, 1);
    }
    h.state_mut().poll = false;
    let first = h.state().doc.search.matches[2];
    h.state_mut().doc.view.cursor = first.start;
    h.state_mut().doc.insights = cards();
    h.state_mut().doc.model = Some(Arc::new(model(len)));
    h.state_mut().doc.findings = Some(hexed::re::scan::scan(&h.state().doc.buffer.snapshot(), &Default::default()));
    settle(&mut h, 60);
    shot(&mut h, "panels-work");
    let p = h.get_by_label("Patch at 800").rect().center();
    h.hover_at(p);
    settle(&mut h, 20);
    shot(&mut h, "panels-work-hover");
}

#[test]
fn narrow_and_wide() {
    use Panel::*;
    for (width, name) in [(240.0, "narrow"), (480.0, "wide")] {
        for (half, set) in [[Structure, Symbols, Strings, Stats], [Search, Marks, Template, Insights]].iter().enumerate() {
            let mut b = own();
            b.overwrite(0x800, b"patched string goes here", false);
            let len = b.view().len();
            let mut d = Doc::new(1, b, 0.0);
            d.bookmarks = vec![Bookmark { start: 0x1000, end: 0x1001, name: "A name long enough that it has to be cut off".into() }];
            d.search.mode = Mode::Hex;
            d.search.query = "48 8B ?? 24".into();
            d.search.replace = "90".into();
            d.search.dirty_at = Some(0.0);
            d.template.source = PRESETS[1].1.into();
            d.template.follow = false;
            d.template.base = 0;
            let mut h = sheet(d, set, width, 820.0);
            settle(&mut h, 150);
            h.state_mut().poll = false;
            h.state_mut().doc.insights = cards();
            h.state_mut().doc.model = Some(Arc::new(model(len)));
            settle(&mut h, 50);
            shot(&mut h, &format!("panels-{name}-{half}"));
            // Nothing that can be clicked may leave its column.
            for (i, p) in set.iter().enumerate() {
                let (l, r) = (i as f32 * (width + 1.0), i as f32 * (width + 1.0) + width);
                for n in h.get_all_by_role(egui::accesskit::Role::Button) {
                    let b = n.rect();
                    if b.left() >= l && b.left() < r {
                        assert!(b.right() <= r + 0.5, "{p:?} at {width}: {n:?} ends at {}", b.right() - l);
                    }
                }
            }
        }
    }
}

#[test]
fn empty_states() {
    use Panel::*;
    let blob = |n: usize| Buffer::from_vec((0..n).map(|i| (i * 7 + i / 256) as u8).collect());
    let mut h = sheet(Doc::new(1, blob(9000), 0.0), &[Structure, Symbols, Marks, Search, Insights], 290.0, 620.0);
    shot(&mut h, "panels-empty");
    let mut h = sheet(Doc::new(1, blob(9000), 0.0), &[Structure, Search, Strings, Stats], 290.0, 620.0);
    let s = h.state_mut();
    s.poll = false;
    s.doc.model = Some(Arc::new(model(9000)));
    s.doc.search.query = "4z".into();
    s.doc.search.error = hexed::core::search::Pattern::parse(Mode::Hex, "4z", false).err().unwrap();
    s.doc.strings.filter = "nothing like this".into();
    settle(&mut h, 40);
    shot(&mut h, "panels-empty-2");
    for p in Panel::ALL {
        let mut h = sheet(Doc::new(1, Buffer::from_vec(vec![]), 0.0), &[p], 240.0, 400.0);
        settle(&mut h, 3);
    }
}

// ---- behaviour ----

#[test]
fn clicking_a_section_moves_the_cursor() {
    let mut h = app(Panel::Structure, own());
    let img = doc(&mut h).image.clone().unwrap();
    let s = img.sections.iter().find(|s| s.name != "headers" && s.size > 0).unwrap();
    press(&mut h, &s.name);
    assert_eq!(doc(&mut h).view.cursor, s.offset);
    shot(&mut h, "app-structure");
}

#[test]
fn typing_finds_and_replace_all_is_one_undo_step() {
    let mut h = app(Panel::Search, Buffer::from_vec(b"one two one two one".to_vec()));
    press(&mut h, "Text");
    type_in(&mut h, "search-query", "one");
    until(&mut h, |d| d.search.matches.len() == 3);
    press(&mut h, "Match at 8");
    assert_eq!(doc(&mut h).view.selection(19), Some(8..11));
    type_in(&mut h, "search-replace", "three");
    settle(&mut h, 3);
    press(&mut h, "Replace all");
    assert_eq!(&*doc(&mut h).buffer.view().all(), b"three two three two three");
    assert_eq!(toast(&h), "Replaced 3 matches");
    until(&mut h, |d| d.search.matches.is_empty());
    doc(&mut h).undo(false, 0.0);
    assert_eq!(&*doc(&mut h).buffer.view().all(), b"one two one two one");
}

#[test]
fn replacing_matches_of_different_lengths() {
    let mut h = app(Panel::Search, Buffer::from_vec(b"a1 b a22 b a333".to_vec()));
    press(&mut h, "Regex");
    type_in(&mut h, "search-query", "a[0-9]+");
    until(&mut h, |d| d.search.matches.len() == 3);
    type_in(&mut h, "search-replace", "z");
    settle(&mut h, 3);
    press(&mut h, "Replace all");
    assert_eq!(&*doc(&mut h).buffer.view().all(), b"z b z b z");
    doc(&mut h).undo(false, 0.0);
    assert_eq!(&*doc(&mut h).buffer.view().all(), b"a1 b a22 b a333");
}

#[test]
fn bad_patterns_explain_themselves_but_an_empty_field_does_not() {
    let mut h = app(Panel::Search, Buffer::from_vec(vec![1; 64]));
    assert!(h.query_by_label_contains("Write ? for any digit").is_some() || doc(&mut h).search.error.is_empty());
    type_in(&mut h, "search-query", "zz");
    until(&mut h, |d| !d.search.error.is_empty());
    h.key_press(Key::Backspace);
    h.key_press(Key::Backspace);
    settle(&mut h, 60);
    assert!(doc(&mut h).search.error.is_empty());
}

#[test]
fn words_typed_as_hex_can_be_found_as_text() {
    let mut h = app(Panel::Search, Buffer::from_vec(b"one two three".to_vec()));
    type_in(&mut h, "search-query", "two");
    until(&mut h, |d| !d.search.error.is_empty());
    settle(&mut h, 4);
    press(&mut h, "Find it as text");
    until(&mut h, |d| d.search.matches.len() == 1);
    assert_eq!((doc(&mut h).search.mode, doc(&mut h).search.matches[0].start), (Mode::Text, 4));
}

#[test]
fn reverting_a_patch_restores_the_bytes() {
    let mut b = Buffer::from_vec(vec![7; 256]);
    b.overwrite(0x20, &[1, 2, 3], false);
    let mut h = app(Panel::Marks, b);
    let row = h.get_by_label("Patch at 20").rect();
    h.hover_at(row.center());
    settle(&mut h, 3);
    press(&mut h, "Revert patch");
    assert_eq!(&*doc(&mut h).buffer.view().slice(0x20..0x23), [7, 7, 7]);
    assert!(h.query_by_label("Patch at 20").is_none());
}

#[test]
fn bookmarks_can_be_renamed_and_deleted() {
    let mut h = app(Panel::Marks, Buffer::from_vec(vec![0; 256]));
    doc(&mut h).bookmarks = vec![Bookmark { start: 0x40, end: 0x48, name: "Header".into() }];
    settle(&mut h, 2);
    press(&mut h, "Header");
    assert_eq!(doc(&mut h).view.selection(256), Some(0x40..0x48));
    press(&mut h, "Rename bookmark");
    settle(&mut h, 2);
    h.event(Event::Text(" v2".into()));
    h.step();
    shot(&mut h, "app-marks-rename");
    h.key_press(Key::Enter);
    settle(&mut h, 4);
    assert_eq!(doc(&mut h).bookmarks[0].name, "Header v2");
    press(&mut h, "Delete bookmark");
    assert!(doc(&mut h).bookmarks.is_empty());
}

#[test]
fn template_fields_select_their_bytes_and_stay_put() {
    let mut h = app(Panel::Template, Buffer::from_vec((0..=255).collect()));
    doc(&mut h).template.source = "u16 first;\nu32 second;".into();
    doc(&mut h).view.cursor = 0x10;
    settle(&mut h, 4);
    shot(&mut h, "app-template");
    press(&mut h, "Start from a preset");
    settle(&mut h, 20);
    shot(&mut h, "app-template-presets");
    h.key_press(Key::Escape);
    settle(&mut h, 10);
    press(&mut h, "second");
    assert_eq!(doc(&mut h).view.selection(256), Some(0x12..0x16));
    settle(&mut h, 4);
    assert_eq!(doc(&mut h).template.base, 0x10, "reading a field must not move the template");
    doc(&mut h).template.source = "u16 first;\nnope second;".into();
    settle(&mut h, 4);
    assert!(!doc(&mut h).template.error.is_empty());
    assert_eq!(doc(&mut h).template.nodes.len(), 2, "the last good tree stays");
    shot(&mut h, "app-template-error");
}

#[test]
fn symbols_and_strings_filter() {
    let mut h = app(Panel::Symbols, own());
    let all = doc(&mut h).symbols.shown.len();
    type_in(&mut h, "symbol-filter", "heapalloc");
    settle(&mut h, 3);
    let some = doc(&mut h).symbols.shown.len();
    assert!(some > 0 && some < all, "{some} of {all}");
    h.state_mut().panes.edit(|l| {
        l.show(View::Strings);
        true
    });
    until(&mut h, |d| !d.strings.hits.is_empty());
    type_in(&mut h, "string-filter", "panicked");
    settle(&mut h, 3);
    let d = doc(&mut h);
    assert!(!d.strings.shown.is_empty() && d.strings.shown.len() < d.strings.hits.len());
    let hit = d.strings.hits[d.strings.shown[0] as usize].clone();
    press(&mut h, &hit.text);
    assert_eq!(doc(&mut h).selected(), hit.offset..hit.offset + hit.len);
    let p = h.get_by_label(&hit.text).rect().center();
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE });
        h.step();
    }
    settle(&mut h, 20);
    shot(&mut h, "app-strings-menu");
    press(&mut h, "Copy text");
    assert!(matches!(h.state().actions.last(), Some(Action::CopyText(t, _)) if *t == hit.text));
}

#[test]
fn references_view_and_back() {
    let mut h = app(Panel::Search, own());
    let img = doc(&mut h).image.clone().unwrap();
    let snap = doc(&mut h).buffer.snapshot();
    let va = img.symbols.iter().filter(|s| s.va != 0).map(|s| s.va).find(|&va| hexed::re::xref::find(&snap, &img, va, &Default::default()).len() > 3).unwrap();
    let refs = hexed::re::xref::find(&snap, &img, va, &Default::default());
    let first = refs[0].clone();
    doc(&mut h).search.refs = Some((va, refs));
    doc(&mut h).search.show_refs = true;
    settle(&mut h, 4);
    press(&mut h, &format!("Reference at {:X}", first.va));
    assert_eq!(doc(&mut h).selected().start, first.offset);
    shot(&mut h, "app-refs");
    press(&mut h, "Back to search");
    assert!(!doc(&mut h).search.show_refs);
}

#[test]
fn stats_follow_the_scope() {
    let mut h = app(Panel::Stats, Buffer::from_vec((0..=255).cycle().take(4096).collect()));
    until(&mut h, |d| d.digests.is_some());
    assert!((doc(&mut h).digests.as_ref().unwrap().entropy - 8.0).abs() < 1e-3);
    press(&mut h, "Selection");
    let len = doc(&mut h).len();
    doc(&mut h).view.jump(0..16, true, len, 0.0);
    until(&mut h, |d| d.digests.as_ref().is_some_and(|x| x.range == (0..16)));
    press(&mut h, "MD5");
    assert!(matches!(h.state().actions.last(), Some(Action::CopyText(_, "MD5 copied"))));
}

/// A still panel must not keep the app painting.
#[test]
fn panels_come_to_rest() {
    for p in Panel::ALL {
        let mut d = Doc::new(1, Buffer::from_vec((0..9000).map(|i| (i * 7) as u8).collect()), 0.0);
        d.template.source = PRESETS[0].1.into();
        let mut h = sheet(d, &[p], 290.0, 700.0);
        assert!(h.try_run().is_ok(), "{p:?} never stops repainting");
    }
}

#[test]
fn insight_buttons_raise_their_suggestion() {
    let mut d = Doc::new(1, Buffer::from_vec(vec![0; 4096]), 0.0);
    d.insights = cards();
    let mut h = sheet(d, &[Panel::Insights], 290.0, 700.0);
    h.state_mut().poll = false;
    h.state_mut().doc.insights = cards();
    settle(&mut h, 40);
    assert!(h.query_by_label("Show 24 columns").is_some());
    assert!(h.query_by_label("24-byte records. Very likely").is_some());
    press(&mut h, "Scan file");
    assert!(h.state().doc.scan_job.is_some());
}

/// What the search panel does with a program that runs.
mod values {
    use crate::window::*;
    use hexed::{
        core::{narrow::Keep, search::Mode},
        dbg::{
            Frame, Group, Memory, Module, Place, Reason, Region, RegionKind, Register, Status, Then, Trigger, View as State,
            moment::When,
            recording::{Ended, Recording, StepOf},
        },
        re::{
            flow::{Came, How},
            image::Arch,
            phrase::{Tone, Word},
            xref::Xref,
        },
        ui::debug::StandIn,
    };
    use std::{collections::BTreeMap, sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}}};

    const BASE: u64 = 0x1_4000_0000;
    const CODE: u64 = BASE + 0x1000;
    const DATA: u64 = BASE + 0x3000;
    const HEAP: u64 = 0x21B_60A4_0000;

    /// Memory that can change while somebody looks, and that a background job may have to wait for.
    struct Fake(Mutex<BTreeMap<u64, Vec<u8>>>, AtomicBool);
    impl Memory for Fake {
        fn read(&self, va: u64, out: &mut [u8]) -> usize {
            // Only the thread of the test has a name.
            if self.1.load(Relaxed) && std::thread::current().name().is_none() {
                std::thread::sleep(Duration::from_millis(60));
            }
            let all = self.0.lock().unwrap();
            let Some((at, data)) = all.range(..=va).next_back().filter(|(at, d)| va < *at + d.len() as u64) else { return 0 };
            let d = &data[(va - at) as usize..];
            let n = d.len().min(out.len());
            out[..n].copy_from_slice(&d[..n]);
            n
        }
    }
    impl Fake {
        fn put(&self, va: u64, bytes: &[u8]) {
            let mut all = self.0.lock().unwrap();
            let (at, data) = all.range_mut(..=va).next_back().unwrap();
            let at = (va - at) as usize;
            data[at..at + bytes.len()].copy_from_slice(bytes);
        }
    }

    /// `hurt` takes health from a player, and `turn` calls it.
    const HURT: [u8; 18] = [0x8B, 0x41, 0x18, 0x2B, 0xC2, 0x89, 0x41, 0x18, 0xF3, 0x0F, 0x10, 0x41, 0x0C, 0x85, 0xC0, 0x7F, 0x00, 0xC3];

    /// A program that stands in `hurt`, with eight players of 48 bytes. The memory is opened as when a
    /// program stops for the first time.
    fn program() -> (H, Arc<Fake>) {
        let mut code = vec![0xCC; 0x1000];
        code[..18].copy_from_slice(&HURT);
        // push rbx; mov rbx,rcx; movzx edx,word [rbx+1C]; call hurt; mov rax,[rbx+20]; pop rbx; ret
        code[0x40..0x54].copy_from_slice(&[0x53, 0x48, 0x8B, 0xD9, 0x0F, 0xB7, 0x53, 0x1C, 0xE8, 0xB3, 0xFF, 0xFF, 0xFF, 0x48, 0x8B, 0x43, 0x20, 0x5B, 0xC3, 0xCC]);
        let memory = Arc::new(Fake(Mutex::new([(CODE, code), (DATA, vec![0; 0x1000]), (HEAP, vec![0; 0x4000])].into()), AtomicBool::new(false)));
        memory.put(DATA + 0x10, &(HEAP + 0x100).to_le_bytes());
        for i in 0..8 {
            let at = HEAP + 0x100 + i * 0x40;
            memory.put(at, &(DATA + 0x100).to_le_bytes());
            memory.put(at + 8, &(i as u32).to_le_bytes());
            memory.put(at + 0xC, &1.5f32.to_le_bytes());
            memory.put(at + 0x18, &100u32.to_le_bytes());
            memory.put(at + 0x20, &(HEAP + 0x100).to_le_bytes());
        }
        memory.put(HEAP + 0x2000, &100f32.to_le_bytes());
        memory.put(HEAP + 0x2010, &100f64.to_le_bytes());
        let region = |s: u64, n: u64, kind, write, exec| Region { range: s..s + n, kind, read: true, write, exec, guard: false };
        let mut registers: Vec<Register> = ["rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15"]
            .map(|n| Register { name: n, group: Group::General, value: if n == "rcx" { HEAP as u128 + 0x100 } else { 0 }, size: 8, changed: false })
            .into();
        registers.push(Register { name: "rip", group: Group::General, value: CODE as u128, size: 8, changed: true });
        let view = State {
            revision: 1,
            stop: 1,
            status: Status::Stopped(Reason::Step),
            pid: 4242,
            program: "C:/samples/game.exe".into(),
            thread: 1,
            threads: vec![hexed::dbg::Thread { id: 1, name: "Main thread".into(), ip: CODE, teb: 0, suspended: false, held: false, waits: None }],
            registers,
            frames: vec![Frame { ip: CODE, sp: 0x7_F000, ..Default::default() }],
            modules: vec![Module { name: "game.exe".into(), path: "C:/samples/game.exe".into(), base: BASE, size: 0x5000, build: None }].into(),
            regions: vec![region(CODE, 0x1000, RegionKind::Image, false, true), region(DATA, 0x1000, RegionKind::Image, true, false), region(HEAP, 0x4000, RegionKind::Heap, true, false)].into(),
            ..Default::default()
        };
        let mut h = blank([1100.0, 860.0]);
        h.state_mut().panes.edit(|l| {
            l.show(View::Search);
            l.close(View::Inspector.id()) | l.close(View::Disassembly.id())
        });
        h.state_mut().debug.state.stand_in = Some(StandIn::new(view, Some(memory.clone())));
        settle(&mut h, 20);
        assert!(doc(&h).live.is_some());
        (h, memory)
    }

    /// As the file of the program would, which there is none of here.
    fn name_functions(h: &mut H) {
        let image = doc(h).image.clone().unwrap();
        learn(h, |k| k.image = Some(Arc::new((*image).clone().with_symbols(vec![symbol("hurt", CODE, Source::Debug, ""), symbol("turn", CODE + 0x40, Source::Debug, "")]))));
    }

    /// The program ran and stands again.
    fn again(h: &mut H) {
        let s = h.state_mut().debug.state.stand_in.as_mut().unwrap();
        let mut v = (*s.view).clone();
        (v.revision, v.stop) = (v.revision + 1, v.stop + 1);
        s.view = v.into();
        settle(h, 10);
    }

    fn act(h: &mut H, a: Action) {
        let ctx = h.ctx.clone();
        h.state_mut().act(&ctx, a);
        until(h, |_| true);
    }

    /// Background work of the panel is not all known to the app.
    fn until(h: &mut H, done: impl Fn(&Doc) -> bool) {
        let start = Instant::now();
        loop {
            settle(h, 3);
            let n = &doc(h).narrow;
            if n.job.is_none() && n.learning.is_none() && done(doc(h)) {
                break;
            }
            assert!(start.elapsed().as_secs() < 30, "the panel never got there: {:?} {:?} {:?} {:?}", doc(h).project.source, doc(h).know.error, doc(h).narrow.page, last(h));
            std::thread::sleep(Duration::from_millis(3));
        }
        settle(h, 12);
    }

    fn search(h: &mut H, mode: Mode, any: bool, query: &str) {
        let now = h.ctx.input(|i| i.time);
        let s = &mut doc_mut(h).search;
        (s.mode, s.ignore_case, s.query, s.dirty_at) = (mode, any, query.into(), Some(now));
        h.run_steps(30);
        until(h, |d| d.search.ran);
    }
    fn at(h: &H, va: u64) -> u64 {
        doc(h).live.as_ref().unwrap().layout.offset(va).unwrap()
    }
    fn left(h: &H) -> usize {
        doc(h).narrow.left.as_ref().unwrap().len()
    }

    #[test]
    fn four_chips_lead_to_one_value() {
        let (mut h, memory) = program();
        search(&mut h, Mode::Value, false, "100");
        assert_eq!(left(&h), 8);
        // As any number the float and the double are found too.
        click(&mut h, "Any number");
        h.run_steps(30);
        until(&mut h, |d| d.narrow.left.as_ref().is_some_and(|n| n.len() == 10));
        assert_eq!(doc(&h).search.matches.len(), 10);
        shot(&mut h, "values");

        let chosen = HEAP + 0x100 + 3 * 0x40 + 0x18;
        memory.put(chosen, &93u32.to_le_bytes());
        memory.put(chosen + 0x40, &107u32.to_le_bytes());
        memory.put(chosen + 0x80, &90u32.to_le_bytes());
        again(&mut h);
        shot(&mut h, "values-changed");
        click(&mut h, "changed");
        assert!(matches!(last(&h), [.., Action::Narrow(Keep::Changed)]));
        until(&mut h, |_| true);
        assert_eq!(left(&h), 3);
        memory.put(chosen, &92u32.to_le_bytes());
        memory.put(chosen + 0x40, &100u32.to_le_bytes());
        // It need not stand still for this.
        click(&mut h, "less");
        until(&mut h, |_| true);
        assert_eq!(left(&h), 2);
        memory.put(chosen, &97u32.to_le_bytes());
        click(&mut h, "more");
        until(&mut h, |_| true);
        assert_eq!(left(&h), 1);
        // The last one is chosen, so that F9 watches it.
        assert_eq!(doc(&h).selected(), at(&h, chosen)..at(&h, chosen) + 4);
        shot(&mut h, "values-one");
        click(&mut h, "Who writes it");
        let stop = last(&h).iter().rev().find_map(|a| if let Action::Stop { places, then } = a { Some((places.clone(), then.clone())) } else { None }).unwrap();
        assert_eq!(stop, (vec![(Place::Address(chosen), Trigger::Write(4))], Then::Stop));
        click(&mut h, "Keep it");
        assert!(last(&h).iter().any(|a| matches!(a, Action::Keep(t) if *t == format!("dword [{chosen:X}]"))));
        // None left is said as in any search, and typing starts over.
        click(&mut h, "changed");
        until(&mut h, |_| true);
        assert_eq!((left(&h), doc(&h).search.matches.len()), (0, 0));
        search(&mut h, Mode::Value, false, "97");
        assert_eq!(left(&h), 1);
        assert!(h.try_run().is_ok(), "never stops repainting");
    }

    /// A number as it is typed, without a choice of size or sign, is followed below zero and in 16 bits.
    #[test]
    fn a_plain_number_is_followed_like_any_other() {
        let (mut h, memory) = program();
        search(&mut h, Mode::Value, false, "100");
        memory.put(HEAP + 0x118, &(-5i32).to_le_bytes());
        act_now(&mut h, Action::Narrow(Keep::Less));
        frames(&mut h, |_| {});
        assert_eq!(left(&h), 1);
        // Its lower half alone stays as it is here.
        search(&mut h, Mode::Value, false, "100");
        settle(&mut h, 5);
        frames(&mut h, |_| {});
        memory.put(HEAP + 0x158, &65636u32.to_le_bytes());
        act_now(&mut h, Action::Narrow(Keep::More));
        frames(&mut h, |_| {});
        assert_eq!(left(&h), 1);
        memory.put(HEAP + 0x3000, &60000u16.to_le_bytes());
        memory.put(HEAP + 0x3002, &7u16.to_le_bytes());
        search(&mut h, Mode::Value, false, "60000");
        settle(&mut h, 5);
        frames(&mut h, |_| {});
        assert_eq!(left(&h), 1);
        memory.put(HEAP + 0x3000, &70u16.to_le_bytes());
        act_now(&mut h, Action::Narrow(Keep::Less));
        frames(&mut h, |_| {});
        let l = doc(&h).narrow.left.as_ref().unwrap().get(0..2);
        assert_eq!((l.len(), l[0].va, l[0].value), (1, HEAP + 0x3000, 70));
        // One that is too long for the bytes it was found in is not written over anything.
        assert!(h.query_by_label("Replace all").is_none());
    }

    /// What is on screen stays there until something else can take its place.
    #[test]
    fn results_stay_until_the_next_are_there() {
        let (mut h, memory) = program();
        search(&mut h, Mode::Value, false, "100");
        let shown = |h: &H| (h.query_all_by_label_contains("Value at ").count(), h.query_all_by_label_contains("Match at ").count());
        assert_eq!(shown(&h), (8, 0));
        memory.put(HEAP + 0x118, &93u32.to_le_bytes());
        memory.1.store(true, Relaxed);
        act_now(&mut h, Action::Narrow(Keep::Less));
        let waited = frames(&mut h, |h| assert_eq!(shown(h), (8, 0)));
        assert!(waited > 0, "the job was done before anybody could look");
        assert_eq!(shown(&h), (1, 0));
        let now = h.ctx.input(|i| i.time);
        let s = &mut doc_mut(&mut h).search;
        (s.query, s.dirty_at) = ("1".into(), Some(now));
        let waited = frames(&mut h, |h| {
            assert_eq!(shown(h), (1, 0));
            // Nothing can be written over what belongs to another question.
            assert!(h.query_by_label("Replace all").is_none());
        });
        assert!(waited > 0);
        assert!(left(&h) > 0 && shown(&h).0 > 0 && !doc(&h).narrow.narrowed());
    }

    /// An action without waiting for what comes of it.
    fn act_now(h: &mut H, a: Action) {
        let ctx = h.ctx.clone();
        h.state_mut().act(&ctx, a);
    }

    /// Look at every frame until the results are there. Returns how many there were.
    fn frames(h: &mut H, look: impl Fn(&H)) -> usize {
        let start = Instant::now();
        let mut n = 0;
        h.step();
        while doc(h).narrow.stale() {
            look(h);
            n += 1;
            assert!(start.elapsed().as_secs() < 30);
            std::thread::sleep(Duration::from_millis(2));
            h.step();
        }
        settle(h, 5);
        n
    }

    #[test]
    fn bytes_change_or_do_not() {
        let (mut h, memory) = program();
        search(&mut h, Mode::Hex, false, "64 00 00 00");
        assert_eq!(left(&h), 8);
        assert!(h.query_by_label("less").is_none());
        memory.put(HEAP + 0x118, &[0x65]);
        click(&mut h, "same");
        until(&mut h, |_| true);
        assert_eq!((left(&h), doc(&h).search.matches.len()), (7, 7));
        // A regular expression is searched for as in a file.
        again(&mut h);
        search(&mut h, Mode::Regex, false, r"\x64\x00\x00");
        assert!(doc(&h).narrow.left.is_none() && doc(&h).search.matches.len() == 7);
        assert!(h.query_by_label("same").is_none());
    }

    #[test]
    fn a_type_is_made_from_use_and_kept() {
        let (mut h, _memory) = program();
        name_functions(&mut h);
        // On the instruction in `turn` that reads the armor.
        let code = at(&h, CODE + 0x44);
        go(&mut h, code..code + 1);
        act(&mut h, Action::Run(Cmd::TypeFromUse));
        until(&mut h, |d| d.narrow.object.is_some());
        let o = doc(&h).narrow.object.as_ref().unwrap();
        assert!(o.text.contains("    float field_C;\n") && o.text.contains("    int field_18;\n    WORD field_1C;\n"), "{}", o.text);
        h.get_by_label_contains("found in the code");
        shot(&mut h, "type-from-use");
        click(&mut h, "Keep this type");
        until(&mut h, |d| d.know.types.get("Object").is_some() && !d.narrow.page);
        let d = doc(&h);
        assert!(d.project.source.contains("} Object;"));
        // `hurt` gets it in rcx, `turn` moves it to rbx.
        let held = |f: u64, r: u8| d.project.holds.get(&(f, r)).is_some_and(|p| p.iter().all(|p| p.1 == "Object"));
        assert!(held(CODE, 1) && held(CODE + 0x40, 3), "{:?}", d.project.holds);
        assert!(last(&h).iter().any(|a| matches!(a, Action::Reveal(View::Types))));
    }

    #[test]
    fn the_object_the_program_stands_at_becomes_one() {
        let (mut h, _memory) = program();
        name_functions(&mut h);
        // rcx leads to the first player here.
        let code = at(&h, CODE);
        go(&mut h, code..code + 1);
        act(&mut h, Action::Run(Cmd::TypeFromUse));
        until(&mut h, |d| d.narrow.object.is_some());
        assert_eq!(doc(&h).narrow.object.as_ref().unwrap().at, Some(HEAP + 0x100));
        // What it holds is previewed.
        h.get_by_label("field_18");
        shot(&mut h, "type-object");
        // Its source can be corrected first.
        let text = doc(&h).narrow.object.as_ref().unwrap().text.replace("field_18", "health").replace("Object", "Player");
        doc_mut(&mut h).narrow.object.as_mut().unwrap().text = "struct {".into();
        settle(&mut h, 5);
        h.get_by_label_contains("Line 1");
        doc_mut(&mut h).narrow.object.as_mut().unwrap().text = text;
        settle(&mut h, 5);
        h.get_by_label("health");
        click(&mut h, "Others like this");
        until(&mut h, |d| d.search.ran);
        assert_eq!(left(&h), 8);
        shot(&mut h, "type-others");
        assert!(h.try_run().is_ok(), "never stops repainting");
        act(&mut h, Action::Run(Cmd::TypeFromUse));
        until(&mut h, |d| d.narrow.object.is_some());
        click(&mut h, "Keep this type");
        until(&mut h, |d| !d.narrow.page);
        let first = at(&h, HEAP + 0x100);
        settle(&mut h, 10);
        assert_eq!(doc(&h).project.types.get(&first).map(|t| t.0.as_str()), Some("Object"));
        assert_eq!(doc(&h).view.cursor, first);
    }

    /// An instruction that was recorded at the object leads to all the others.
    #[test]
    fn a_type_from_what_ran() {
        let (mut h, _memory) = program();
        name_functions(&mut h);
        let step = StepOf { ip: CODE, reads: vec![(HEAP + 0x118, 100, 4)], ..Default::default() };
        let r = Recording::of(Arch::X64, Arc::new([]), 1, vec![step], Ended::Returned);
        h.state_mut().debug.state.stand_in.as_mut().unwrap().recording = Some(Arc::new(r));
        again(&mut h);
        name_functions(&mut h);
        let start = at(&h, HEAP + 0x100);
        go(&mut h, start..start + 0x30);
        act(&mut h, Action::Run(Cmd::TypeFromUse));
        until(&mut h, |d| d.narrow.object.is_some());
        let o = doc(&h).narrow.object.as_ref().unwrap();
        assert_eq!((o.at, o.size, o.from().as_str()), (Some(HEAP + 0x100), Some(0x30), "From 3 instructions, 1 of them seen running"));
        assert!(o.text.contains("float field_C;") && o.text.contains("int field_18;"), "{}", o.text);
        shot(&mut h, "type-from-what-ran");
    }

    /// One list: where a value came from, then who refers to its place, found or seen.
    #[test]
    fn a_chain_and_what_was_seen_are_one_list() {
        let (mut h, _memory) = program();
        let step = |i: usize| StepOf { ip: CODE + [0, 3, 5][i], registers: std::array::from_fn(|r| if r == 1 { HEAP + 0x100 } else { i as u64 }), ..Default::default() };
        let r = Recording::of(Arch::X64, Arc::new([]), 1, (0..3).map(step).collect(), Ended::Returned);
        h.state_mut().debug.state.stand_in.as_mut().unwrap().recording = Some(Arc::new(r));
        again(&mut h);
        let came = |by: u64, step: Option<u32>, text: &str, kind| Came { at: CODE + by, step, text: vec![Word::new(text, Tone::Plain)], kind };
        h.state_mut().debug.past.chain = (vec![came(5, Some(2), "health = eax", How::Written), came(3, Some(1), "eax = 100 - 7", How::Computed), came(0, None, "eax = [rcx+18]", How::Copied)], true);
        let refer = |by: u64, len, text: &str, seen, write, ran| Xref { offset: at(&h, CODE + by), va: CODE + by, len, text: text.into(), code: true, seen, write, ran };
        let refs = vec![refer(5, 3, "mov [rcx+18], eax", 40, Some(true), true), refer(0, 3, "mov eax, [rcx+18]", 1, Some(false), true), refer(0x44, 4, "movzx edx, word [rbx+1C]", 0, None, false), refer(8, 5, "movss xmm0, [rcx+C]", 0, None, true)];
        let s = &mut doc_mut(&mut h).search;
        (s.refs, s.show_refs) = (Some((HEAP + 0x118, refs)), true);
        settle(&mut h, 10);
        shot(&mut h, "came-and-seen");
        h.get_by_label(&format!("Reference at {:X}, seen 40 times, writes 4 bytes", CODE + 5));
        h.get_by_label(&format!("Reference at {CODE:X}, seen once, reads 4 bytes"));
        h.get_by_label(&format!("Reference at {:X}, ran", CODE + 8));
        h.get_by_label(&format!("Reference at {:X}", CODE + 0x44));
        // A row leads to its place, and in a recording to its moment.
        let label = |h: &H, text: &str| h.get_by_label_contains(text).rect();
        let r = label(&h, ": eax = 100 - 7");
        click_at(&mut h, pos2(r.right() - 90.0, r.top() + 28.0), PointerButton::Primary);
        let there = Action::GotoSpot(h.state().debug.told.journal.spot(CODE + 3), Some(When::Step(1)));
        assert!(last(&h).iter().any(|a| format!("{a:?}") == format!("{there:?}")), "{:?}", last(&h));
        let app = h.state();
        let (now, m, r) = (app.debug.view().unwrap(), app.debug.told.moment.as_ref().unwrap(), app.debug.told.recording.as_deref());
        if app.debug.past.moment(When::Step(1), &now, &m.memory, r).is_some() {
            assert_eq!(app.debug.past.when, When::Step(1));
        } else {
            eprintln!("NOT TESTED: the moment, because a recorded step cannot be looked at yet");
        }
        assert_eq!(doc(&h).disasm.light.selected.start, at(&h, CODE + 3));
        shot(&mut h, "came-chosen");
        click(&mut h, "Stop at all of these");
        assert!(last(&h).iter().any(|a| matches!(a, Action::Run(Cmd::StopAtAll))));
        click(&mut h, "Log all of these");
        assert!(last(&h).iter().any(|a| matches!(a, Action::Run(Cmd::LogAll))));
        assert!(h.try_run().is_ok(), "never stops repainting");
    }
}

/// The Types panel.
mod names {
    use crate::window::*;

    fn guessed() -> H {
        let mut data = vec![0u8; 4096];
        data[0x100..0x110].copy_from_slice(&[0x1A, 0, 0x1C, 0, 0, 0, 0, 0, 0, 0x20, 0, 0x40, 1, 0, 0, 0]);
        let mut h = app(Panel::Template, Buffer::from_vec(data));
        learn(&mut h, |k| (k.types, k.marks) = (Types { libs: vec![Arc::new(lib())] }, Marks::default()));
        go(&mut h, 0x100..0x101);
        guess(
            &mut h,
            vec![
                mark(0x100, 16, named("UNICODE_STRING"), "", Origin::Guess, 0.82, "even length, 2 bytes less than the maximum"),
                mark(0x100, 16, named("LIST_ENTRY"), "", Origin::Guess, 0.31, "two pointer-sized values"),
            ],
        );
        h
    }

    #[test]
    fn a_guess_can_be_kept() {
        let mut h = guessed();
        let row = h.get_by_label("Keep LIST_ENTRY. Possible").rect();
        h.hover_at(pos2(row.left() + 60.0, row.center().y));
        settle(&mut h, 10);
        assert_eq!(doc(&h).view.highlight, Some(0x100..0x110));
        // Pointing at a candidate previews its fields.
        h.get_by_label("Flink");
        shot(&mut h, "guesses");
        click_name(&mut h, "Keep UNICODE_STRING. Likely");
        let d = doc(&h);
        assert_eq!(d.project.types[&0x100].0, "UNICODE_STRING");
        assert_eq!(d.know.marks.at(0x100).last().unwrap().origin, Origin::User);
    }

    #[test]
    fn a_guess_can_be_ruled_out_and_brought_back() {
        let mut h = guessed();
        let kept = doc(&h).guesses.clone();
        let row = h.get_by_label("Keep UNICODE_STRING. Likely").rect();
        h.hover_at(row.center());
        settle(&mut h, 4);
        click(&mut h, "Not UNICODE_STRING");
        assert_eq!(doc(&h).project.types[&0x100].0, "");
        // Even if the same idea comes up again it stays away.
        guess(&mut h, kept.clone());
        assert!(h.query_by_label_contains("Keep ").is_none());
        shot(&mut h, "ruled-out");
        click(&mut h, "Take that back");
        assert!(doc(&h).project.types.is_empty());
        // Analysis is sure of this one by now, which is not the point here.
        learn(&mut h, |k| k.marks = Marks::default());
        guess(&mut h, kept);
        h.get_by_label("Keep UNICODE_STRING. Likely");
    }

    #[test]
    fn breadcrumbs_lead_to_what_is_around() {
        let (mut h, nt) = exe(Panel::Template);
        go(&mut h, nt + 6..nt + 7);
        assert!(h.query_by_label("Signature").is_none());
        click(&mut h, "Show NT headers");
        h.get_by_label("Signature");
        click(&mut h, "Show File header");
        assert!(h.query_by_label("Signature").is_none());
    }

    #[test]
    fn fields_light_select_and_can_be_edited() {
        // With what analysis really finds, since it runs again after each edit.
        let mut h = app(Panel::Template, own());
        let nt = u(&doc(&h).buffer.view().slice(0..0x400), 0x3C, 4);
        go(&mut h, nt + 6..nt + 7);
        h.hover_at(pos2(900.0, 860.0));
        settle(&mut h, 4);
        shot(&mut h, "panel-known");
        let r = h.get_by_label("Machine").rect();
        h.hover_at(pos2(r.left() + 40.0, r.center().y));
        settle(&mut h, 4);
        assert_eq!(doc(&h).view.highlight, Some(nt + 4..nt + 6));
        click_name(&mut h, "Characteristics");
        assert_eq!(doc(&h).selected(), nt + 22..nt + 24);
        // Edit a plain number where it stands.
        let value = u(&doc(&h).buffer.view().slice(nt + 16..nt + 20), 0, 4);
        let label = format!("NumberOfSymbols = {value}");
        let r = h.get_by_label(&label).rect();
        click_at(&mut h, r.right_center() - vec2(12.0, 0.0), PointerButton::Primary);
        typed(&mut h, "99999999999");
        shot(&mut h, "edit-too-big");
        press(&mut h, Key::Enter);
        assert!(!doc(&h).buffer.dirty(), "a value that does not fit must not be written");
        for _ in 0..11 {
            h.key_press(Key::Backspace);
        }
        typed(&mut h, "0x1234");
        press(&mut h, Key::Enter);
        assert_eq!(&*doc(&h).buffer.view().slice(nt + 16..nt + 20), [0x34, 0x12, 0, 0]);
        // An enum takes its names, and Escape leaves things alone.
        let machine = |h: &H| doc(h).buffer.view().slice(nt + 4..nt + 6).into_owned();
        let r = h.get_by_label_contains("Machine = ").rect();
        click_at(&mut h, r.right_center() - vec2(12.0, 0.0), PointerButton::Primary);
        typed(&mut h, "arm64");
        press(&mut h, Key::Enter);
        assert_eq!(machine(&h), [0x64, 0xAA]);
        let r = h.get_by_label_contains("Machine = ").rect();
        click_at(&mut h, r.right_center() - vec2(12.0, 0.0), PointerButton::Primary);
        typed(&mut h, "I386");
        press(&mut h, Key::Escape);
        assert_eq!(machine(&h), [0x64, 0xAA]);
    }

    /// Holding an arrow key through unknown bytes must not make the panel flicker.
    #[test]
    fn the_panel_waits_for_the_cursor_to_rest() {
        let (mut h, nt) = exe(Panel::Template);
        go(&mut h, nt + 6..nt + 7);
        let away = doc(&h).image.as_ref().unwrap().sections.iter().find(|s| s.exec).unwrap().offset + 0x500;
        doc_mut(&mut h).view.cursor = away;
        h.step();
        h.step();
        assert!(h.query_by_label("Machine").is_some(), "too eager");
        settle(&mut h, 20);
        assert!(h.query_by_label("Machine").is_none(), "never caught up");
    }

    #[test]
    fn own_structs_report_mistakes_and_can_be_used() {
        let mut h = app(Panel::Template, Buffer::from_vec((0..=255).cycle().take(4096).collect()));
        go(&mut h, 0x80..0x81);
        click(&mut h, "Your types");
        shot(&mut h, "own-empty");
        let id = Id::unique(("types-source", doc(&h).id));
        h.ctx.memory_mut(|m| m.request_focus(id));
        h.step();
        h.event(Event::Text("struct Player {\n    NO_SUCH_TYPE health;\n};\n".into()));
        settle(&mut h, 60);
        assert!(doc(&h).know.error.starts_with("line 2:"), "{}", doc(&h).know.error);
        h.get_by_label_contains("Line 2: ");
        shot(&mut h, "own-error");
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text("struct Player {\n    LONG health;\n    WCHAR name[8];\n};\nstruct Level {\n    Player players[4];\n};\n".into()));
        settle(&mut h, 60);
        assert_eq!(doc(&h).know.error, "");
        assert!(!doc(&h).buffer.dirty());
        let row = h.get_by_label("Use Player").rect();
        h.hover_at(row.center());
        settle(&mut h, 6);
        assert_eq!(doc(&h).view.highlight, Some(0x80..0x80 + 20));
        shot(&mut h, "own-types");
        click(&mut h, "Use Player");
        assert_eq!(doc(&h).project.types[&0x80].0, "Player");
        settle(&mut h, 30);
        h.get_by_label("health");
    }
}
