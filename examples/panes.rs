//! The panes with something in them, without the rest of hexed.
//!
//! `cargo run --example panes` opens it to play with. `-- check` plays a script of made-up input into
//! real windows, prints what happened and closes. Nothing is read from or written to anyone's settings.
#![allow(dead_code)]
use eframe::egui::{
    self, Context, Event, Id, Modifiers, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect, ScrollArea, Sense, Ui, UiBuilder, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
    pos2, vec2,
};
use hexed::{
    core::buffer::Buffer,
    ui::{
        chrome::{self, STATUS, TITLEBAR},
        commands::Cmd,
        doc::{self, Action, Doc},
        hexview,
        look::Look,
        minimap,
        panels::{self, Panel},
        panes::{self, Do, DocRef, Hold, Host, Kind, Pane, Panes, Title, View, monitors, salted},
        settings::Settings,
        theme::{self, *},
        widgets::*,
    },
};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub const RAIL: f32 = chrome::RAIL;

/// Stands in for the app: one file, a program that may be running, and every view.
pub struct Demo {
    pub panes: Panes,
    pub views: Views,
}

pub struct Views {
    pub doc: Doc,
    pub program: bool,
    pub settings: Settings,
    /// Another open file. Panes can be pinned to it.
    pub other: Option<Doc>,
    /// Cursor and scroll position of each pinned pane.
    pub own: HashMap<u64, doc::View>,
    /// What to light in the bytes of which file: what the last frame found under the pointer, and this one.
    lit: Option<(u64, Range<u64>)>,
    found: Option<(u64, Range<u64>)>,
    /// What the views asked for while they were drawn, and which pane that was.
    asked: Vec<(Pane, Action)>,
    /// The grids that were drawn.
    grids: Vec<Id>,
    /// Stands in for the clipboard.
    pub copied: Vec<u8>,
    pub filter: String,
    pub step: u64,
    pub clicked: Option<String>,
    /// Which window each pane was last drawn in, and in what rectangle.
    pub drawn: HashMap<u64, Rect>,
    pub passes: HashMap<u64, u32>,
}

impl Demo {
    pub fn new(buffer: Buffer) -> Self {
        let views = Views {
            doc: Doc::new(1, buffer, 0.0),
            program: false,
            settings: Settings::default(),
            other: None,
            own: HashMap::new(),
            lit: None,
            found: None,
            asked: vec![],
            grids: vec![],
            copied: vec![],
            filter: String::new(),
            step: 3,
            clicked: None,
            drawn: HashMap::new(),
            passes: HashMap::new(),
        };
        Self { panes: Panes::new(""), views }
    }

    pub fn busy(&self) -> bool {
        self.views.doc.activity().is_some()
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let rect = ctx.content_rect();
        let v = &mut self.views;
        v.drawn.clear();
        v.grids.clear();
        v.doc.poll(&ctx, &Default::default());
        if let Some(other) = &mut v.other {
            other.poll(&ctx, &Default::default());
        }
        v.doc.step_scroll(&ctx);
        ui.painter().rect_filled(rect, 0.0, BG());
        let bar = rect.with_max_y(rect.top() + TITLEBAR);
        chrome::titlebar(ui, bar, std::slice::from_ref(&v.doc), 0, None, &mut vec![]);
        let tab = ui.interact(Rect::from_min_size(bar.min + vec2(RAIL, 0.0), vec2(200.0, TITLEBAR)), Id::unique("demo-tab"), Sense::click_and_drag());
        if tab.drag_started() {
            self.panes.lift_new(View::Bytes, v.hold(View::Bytes), Title { icon: ph::BINARY, text: v.doc.name.clone(), ..Default::default() });
        }
        let rail = Rect::from_min_max(pos2(rect.left(), bar.bottom()), pos2(rect.left() + RAIL, rect.bottom() - STATUS));
        self.rail(ui, rail);
        let status = rect.with_min_y(rect.bottom() - STATUS);
        ui.painter().hline(status.x_range(), status.top(), egui::Stroke::new(1.0, LINE()));
        if let Some(p) = self.panes.focused() {
            let t = self.views.title(p);
            text_at(ui, status.left_center() + vec2(16.0, 0.0), &t.text, theme::ui(12.0), DIM(), 300.0);
        }
        let area = Rect::from_min_max(pos2(rail.right(), bar.bottom()), pos2(rect.right(), status.top()));
        ui.painter().vline(rail.right() - 0.5, rail.y_range(), egui::Stroke::new(1.0, LINE()));
        self.panes.debugging(self.views.program);
        self.panes.show(ui, area, &mut self.views);
        self.keyboard(&ctx);
        self.views.carry_out(&ctx);
        // Bytes that were drawn before the view under the pointer light up in the next frame.
        let v = &mut self.views;
        let found = v.found.take();
        if std::mem::replace(&mut v.lit, found.clone()) != found {
            ctx.request_repaint();
        }
        chrome::resize_edges(&ctx);
    }

    /// A grid has the keyboard when its pane does and nothing else wants it, and loses it with its pane.
    fn keyboard(&self, ctx: &Context) {
        let grid = self.panes.focused().filter(|p| p.view == View::Bytes).map(|p| salted(p, grid_id));
        let held = ctx.memory(|m| m.focused());
        if held != grid && held.is_none_or(|h| self.views.grids.contains(&h)) {
            ctx.memory_mut(|m| match grid {
                Some(g) => m.request_focus(g),
                None => m.stop_text_input(),
            });
        }
    }

    fn rail(&mut self, ui: &mut Ui, rect: Rect) {
        for (i, p) in Panel::ALL.into_iter().enumerate() {
            let r = Rect::from_center_size(rect.center_top() + vec2(0.0, 30.0 + 42.0 * i as f32), vec2(34.0, 34.0));
            let mut u = ui.new_child(UiBuilder::new().max_rect(r));
            let on = self.panes.is_open(VIEWS[i]);
            if icon_button(&mut u, p.icon(), p.label(), 34.0).clicked() {
                self.panes.toggle(VIEWS[i]);
            }
            if on {
                accent_rect(ui.painter(), Rect::from_center_size(pos2(rect.left() + 1.0, r.center().y), vec2(2.0, 20.0)), 1.0, 1.0);
            }
        }
    }

    pub fn run(&mut self, ctx: &Context, what: Do) {
        self.panes.run(&what, ctx, &mut self.views);
    }
}

/// The views of the side panels, in the order of `Panel::ALL`.
const VIEWS: [View; 8] = [View::Structure, View::Symbols, View::Strings, View::Search, View::Marks, View::Types, View::Statistics, View::Insights];

/// Different in each pinned pane, while that is drawn or entered.
fn grid_id() -> Id {
    panes::id("demo-hex")
}

fn file_of(p: &Pane) -> Option<u64> {
    match &p.hold {
        Hold::Follow | Hold::Leads => None,
        Hold::File(doc) | Hold::Place(doc, _) => Some(doc.id),
    }
}

impl Views {
    fn file(&self, p: &Pane) -> Option<&Doc> {
        let id = file_of(p).unwrap_or(self.doc.id);
        [Some(&self.doc), self.other.as_ref()].into_iter().flatten().find(|d| d.id == id)
    }

    /// Make another file the active one.
    pub fn switch(&mut self) {
        if let Some(other) = &mut self.other {
            std::mem::swap(&mut self.doc, other);
        }
    }

    /// While `f` runs, the active file is the one the pane is pinned to, with the pane's own cursor and
    /// scroll position. The views need not know that there are several.
    fn lend(&mut self, p: &Pane, f: impl FnOnce(&mut Self)) {
        let Some(id) = file_of(p) else { return f(self) };
        let elsewhere = id != self.doc.id;
        if elsewhere {
            self.switch();
        }
        let mut own = self.own.remove(&p.id).unwrap_or_else(|| {
            let mut v = doc::View::default();
            v.cursor = if let Hold::Place(_, at) = p.hold { at } else { 0 };
            v
        });
        std::mem::swap(&mut own, &mut self.doc.view);
        f(self);
        std::mem::swap(&mut own, &mut self.doc.view);
        self.own.insert(p.id, own);
        if elsewhere {
            self.switch();
        }
    }

    /// Do what was asked for, each with the file and the cursor of the pane it came from.
    fn carry_out(&mut self, ctx: &Context) {
        let now = ctx.input(|i| i.time);
        for (p, a) in std::mem::take(&mut self.asked) {
            let (to, select) = match a {
                Action::Goto(at) => (at..at + 1, false),
                Action::Select(r) => (r, true),
                Action::Write(at, bytes, _) => {
                    self.lend(&p, |v| v.doc.write(at, &bytes, false, now));
                    continue;
                }
                Action::Run(Cmd::Copy) => {
                    self.lend(&p, |v| v.copied = v.doc.buffer.view().slice(v.doc.selected()).to_vec());
                    continue;
                }
                _ => continue,
            };
            // Only where to look is for the bytes that follow, in the file that was clicked.
            if file_of(&p).is_some_and(|id| id != self.doc.id) {
                self.switch();
            }
            let len = self.doc.len();
            self.doc.view.jump(to, select, len, now);
        }
    }

    fn listing(&mut self, ui: &mut Ui, rect: Rect) {
        let mut u = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(8.0, 0.0))));
        u.shrink_clip_rect(rect);
        u.spacing_mut().item_spacing.y = 0.0;
        ScrollArea::vertical().id_salt(hexed::ui::panes::id("demo-listing")).auto_shrink(false).show_rows(&mut u, 20.0, 4000, |ui, rows| {
            for i in rows {
                let (r, resp) = row(ui, 20.0, i as u64 == self.step);
                text_at(ui, r.left_center() + vec2(30.0, 0.0), &format!("{:X}", 0x140001000u64 + 3 * i as u64), mono(12.0), FAINT(), 90.0);
                let op = ["mov", "lea", "call", "test", "je", "xor", "add"][i % 7];
                text_at(ui, r.left_center() + vec2(110.0, 0.0), op, mono(12.0), TEXT(), 60.0);
                text_at(
                    ui,
                    r.left_center() + vec2(150.0, 0.0),
                    ["rax, [rcx+8]", "rdx, [rsp+30]", "Player::update", "al, al", "140001240", "ecx, ecx", "rsp, 28"][i % 7],
                    mono(12.0),
                    LINK(),
                    r.width() - 150.0,
                );
                if resp.clicked() {
                    self.step = i as u64;
                }
            }
        });
    }

    fn inspector(&mut self, ui: &mut Ui, rect: Rect) {
        let mut u = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(16.0, 0.0))));
        u.shrink_clip_rect(rect);
        ScrollArea::vertical().id_salt(hexed::ui::panes::id("demo-inspector")).auto_shrink(false).show(&mut u, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let at = self.doc.view.cursor;
            for (i, name) in ["binary", "u8", "i8", "u16", "i16", "u32", "i32", "u64", "i64", "f32", "f64", "utf-8", "utf-16", "guid", "unix time", "file time", "leb128", "rgb"]
                .into_iter()
                .enumerate()
            {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::hover());
                text_at(ui, r.left_center(), name, theme::ui(12.0), FAINT(), 70.0);
                text_at(ui, r.left_center() + vec2(66.0, 0.0), &format!("{}", (at + 1).wrapping_mul(77 + i as u64 * 1313)), mono(12.5), TEXT(), r.width() - 66.0);
            }
        });
    }

    fn list(&mut self, ui: &mut Ui, rect: Rect, name: &str) {
        let mut u = ui.new_child(UiBuilder::new().max_rect(rect.shrink2(vec2(8.0, 4.0))));
        u.shrink_clip_rect(rect);
        if name == "Modules" {
            field(&mut u, hexed::ui::panes::id("demo-filter"), &mut self.filter, "Filter", ph::FUNNEL_SIMPLE, false, false);
        }
        ScrollArea::vertical().id_salt(hexed::ui::panes::id(name)).auto_shrink(false).show(&mut u, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in 0..60 {
                let (r, resp) = row(ui, 22.0, i == 2);
                text_at(ui, r.left_center() + vec2(8.0, 0.0), &format!("{name} {i}"), theme::ui(12.5), TEXT(), r.width() - 110.0);
                text_right(ui, r.right_center() - vec2(8.0, 0.0), &format!("{:X}", 0x7FF6_0000_1000u64 + i * 0x40), mono(11.5), LINK());
                if resp.clicked() {
                    self.clicked = Some(format!("{name} {i}"));
                    self.doc.view.cursor = i * 16;
                }
                resp.on_hover_text(format!("{name}, number {i}"));
            }
        });
    }
}

impl Host for Views {
    fn title(&self, p: &Pane) -> Title {
        let (icon, text) = match p.view {
            View::Bytes => (ph::BINARY, "Bytes"),
            View::Inspector => (ph::EYEGLASSES, "Inspector"),
            View::Disassembly => (ph::CODE, "Disassembly"),
            View::Map => (ph::ROWS, "File map"),
            View::Registers => (ph::CPU, "Registers"),
            View::Variables => (ph::TREE_VIEW, "Variables"),
            View::Stack => (ph::STACK, "Stack"),
            View::Calls => (ph::LIST_NUMBERS, "Calls"),
            View::Breakpoints => (ph::RECORD, "Breakpoints"),
            View::Threads => (ph::LINE_SEGMENTS, "Threads"),
            View::Modules => (ph::PACKAGE, "Modules"),
            View::Memory => (ph::MEMORY, "Memory"),
            View::Log => (ph::SCROLL, "Log"),
            View::Source => (ph::FILE_CODE, "Source"),
            v => {
                let p = Panel::ALL[VIEWS.iter().position(|w| *w == v).unwrap()];
                (p.icon(), p.label())
            }
        };
        let text = match &p.hold {
            Hold::Follow => text.to_string(),
            Hold::Leads => format!("{text}: where it leads"),
            Hold::File(_) => format!("{text}: {}", self.file(p).map_or("", |d| &d.name)),
            Hold::Place(_, at) => format!("{text}: {at:X}, {}", self.file(p).map_or("", |d| &d.name)),
        };
        Title { icon, text, detail: if p.view == View::Disassembly { "headers (not code)".into() } else { String::new() }, ..Default::default() }
    }

    fn ready(&self, p: &Pane) -> bool {
        (self.program || p.view.kind() != Kind::Debug) && self.file(p).is_some()
    }

    fn least(&self, v: View) -> Vec2 {
        match v.kind() {
            Kind::Bytes if v == View::Map => vec2(48.0, 80.0),
            Kind::Bytes => vec2(360.0, 120.0),
            Kind::Debug => vec2(200.0, 90.0),
            _ => vec2(240.0, 110.0),
        }
    }

    fn bare(&self, v: View) -> Option<f32> {
        match v {
            View::Bytes => Some(hexview::HEADER),
            View::Map => Some(8.0),
            _ => None,
        }
    }

    fn hold(&self, v: View) -> Hold {
        let doc = DocRef { id: self.doc.id, path: self.doc.buffer.path.clone() };
        if matches!(v, View::Bytes | View::Disassembly | View::Inspector) { Hold::Place(doc, self.doc.view.cursor) } else { Hold::File(doc) }
    }

    fn tools(&mut self, ui: &mut Ui, rect: Rect, p: &mut Pane) -> f32 {
        let mut u = ui.new_child(UiBuilder::new().max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
        u.spacing_mut().item_spacing.x = 4.0;
        match p.view {
            View::Disassembly => {
                icon_button(&mut u, ph::CROSSHAIR, "Disassemble from the cursor", 26.0);
                icon_button(&mut u, ph::EYE_SLASH, "Show instruction bytes", 26.0);
                chip(&mut u, "x64", false, "");
            }
            View::Inspector => {
                let r = Rect::from_min_max(pos2(rect.right() - 84.0, rect.top() + 2.0), rect.right_bottom());
                let mut u = ui.new_child(UiBuilder::new().max_rect(r));
                segmented(&mut u, "endian", &[(true, "LE"), (false, "BE")], &mut self.doc.little_endian);
                return r.left();
            }
            _ => return rect.right(),
        }
        u.min_rect().left()
    }

    fn draw(&mut self, ui: &mut Ui, rect: Rect, p: &mut Pane) {
        self.drawn.insert(p.id, rect);
        let p = p.clone();
        self.lend(&p, |v| {
            let mut actions = vec![];
            v.doc.view.highlight = v.lit.clone().filter(|l| p.view == View::Bytes && l.0 == v.doc.id).map(|l| l.1);
            v.view(ui, rect, &p, &mut actions);
            if let Some(r) = v.doc.view.highlight.take().filter(|_| p.view != View::Bytes) {
                v.found = Some((v.doc.id, r));
            }
            v.asked.extend(actions.into_iter().map(|a| (p.clone(), a)));
        });
    }

    fn enter(&mut self, ctx: &Context, p: &Pane) {
        if p.view == View::Bytes {
            ctx.memory_mut(|m| m.request_focus(grid_id()));
        }
    }

    fn begin(&mut self, _: &Context, window: u64, _: Option<&Pane>) -> bool {
        *self.passes.entry(window).or_default() += 1;
        true
    }
}

impl Views {
    fn view(&mut self, ui: &mut Ui, rect: Rect, p: &Pane, actions: &mut Vec<Action>) {
        match p.view {
            View::Bytes => {
                let s = &self.settings;
                let o = hexview::Opts { font_size: s.font_size, colors: s.colors, columns: s.columns, show_va: false, structures: None, against: None, id: grid_id() };
                self.grids.push(o.id);
                hexview::show(ui, rect, &mut self.doc, &Look::empty(), &o, actions);
            }
            View::Map => minimap::show(ui, rect, &mut self.doc, &Look::empty(), None),
            View::Disassembly => self.listing(ui, rect),
            View::Inspector => self.inspector(ui, rect),
            View::Source => {}
            v if v.kind() == Kind::Debug => self.list(ui, rect, &format!("{v:?}")),
            v => {
                let panel = Panel::ALL[VIEWS.iter().position(|w| *w == v).unwrap()];
                let inner = Rect::from_min_max(rect.min + vec2(8.0, 2.0), rect.max - vec2(8.0, 0.0));
                let mut u = ui.new_child(UiBuilder::new().max_rect(inner));
                u.shrink_clip_rect(rect);
                u.spacing_mut().item_spacing.y = 0.0;
                panels::show(&mut u, panel, &mut self.doc, &Look::empty(), &mut self.settings, actions);
            }
        }
    }
}

// ---------------------------------------------------------------- Real windows

type Queue = Arc<Mutex<Vec<(ViewportId, Event)>>>;

/// Puts made-up input where the system's would come in, and keeps the real one out while it does.
struct Hands(Queue);

impl egui::Plugin for Hands {
    fn debug_name(&self) -> &'static str {
        "made-up input"
    }
    fn input_hook(&mut self, _: &Context, input: &mut RawInput) {
        input.events.clear();
        self.0.lock().unwrap().retain(|(to, e)| {
            let mine = *to == input.viewport_id;
            if mine {
                input.events.push(e.clone());
            }
            !mine
        });
    }
}

struct Player {
    demo: Demo,
    /// The script and where it is, or nothing when someone plays with it.
    script: Option<Script>,
    ready: bool,
}

struct Script {
    hands: Queue,
    start: Instant,
    step: usize,
    last: Instant,
    times: Vec<f32>,
    from: Pos2,
}

impl eframe::App for Player {
    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !std::mem::replace(&mut self.ready, true) {
            self.demo.panes.monitors = monitors(frame);
            if self.script.is_some() {
                println!("monitors: {:?}", self.demo.panes.monitors);
            }
        }
        if let Some(s) = &mut self.script {
            s.times.push(s.last.elapsed().as_secs_f32() * 1000.0);
            s.last = Instant::now();
        }
        self.demo.ui(ui);
        self.play(&ctx);
    }
}

impl Player {
    /// One thing after the other. Everything is made up inside of this program.
    fn play(&mut self, ctx: &Context) {
        let Some(s) = &mut self.script else { return };
        let t = s.start.elapsed().as_secs_f32();
        let window = self.demo.panes.layout().windows.first().map(|w| (w.id, ViewportId(Id::unique(("panes-window", w.id)))));
        let send = |to: ViewportId, e: Event| s.hands.lock().unwrap().push((to, e));
        let button = |to: ViewportId, pos: Pos2, pressed: bool| send(to, Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        let title = |v: &Views, w: View| v.drawn.get(&w.id()).map_or(Pos2::ZERO, |r| pos2(r.left() + 40.0, r.top() - 15.0));
        let shoot = |to: ViewportId, name: &'static str| {
            let save = move |c: Arc<egui::ColorImage>| {
                let raw: Vec<u8> = c.pixels().iter().flat_map(|p| p.to_array()).collect();
                if let Some(i) = image::RgbaImage::from_raw(c.resolution()[0] as u32, c.resolution()[1] as u32, raw) {
                    println!("  saved {name}: {:?}", i.save(format!("shots/panes-{name}.png")));
                }
            };
            ctx.send_viewport_cmd_to(to, ViewportCommand::Screenshot(egui::ScreenshotCallback::new(save)));
        };
        let steps = [1.0, 1.6, 1.7, 2.1, 2.3, 3.0, 3.6, 3.7, 5.2, 6.4, 6.6, 7.0, 7.4, 8.0];
        // Continuously drawn except while it is to rest.
        if !(8..10).contains(&s.step) {
            ctx.request_repaint();
        }
        if s.step == 3 {
            // Slowly, as a hand would.
            let k = ((t - 1.7) / 0.35).clamp(0.0, 1.0);
            send(ViewportId::ROOT, Event::PointerMoved(s.from + vec2(1150.0, 60.0) * k));
        }
        if t < steps[s.step] {
            return;
        }
        s.times.sort_by(f32::total_cmp);
        let median = s.times.get(s.times.len() / 2).copied().unwrap_or(0.0);
        let place = |id: ViewportId| ctx.input_for(id, |i| (i.viewport().outer_rect, i.viewport().focused, i.viewport().native_pixels_per_point));
        println!("{t:.2} step {}: frames {:?}, median {median:.1} ms, slowest {:.1} ms", s.step, self.demo.views.passes, s.times.last().unwrap_or(&0.0));
        println!("  main {:?}, other {:?}", place(ViewportId::ROOT), window.map(|w| place(w.1)));
        self.demo.views.passes.clear();
        s.times.clear();
        s.step += 1;
        let v = &self.demo.views;
        let zoom = |y: f32| Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: Modifiers::CTRL,
        };
        match (s.step, window) {
            (1, _) => {
                s.from = title(v, View::Structure);
                send(ViewportId::ROOT, Event::PointerMoved(s.from));
            }
            (2, _) => button(ViewportId::ROOT, s.from, true),
            (4, _) => {
                let ghost = ViewportId(Id::unique("pane-ghost"));
                println!("  lifted: {}, the label is at {:?}", self.demo.panes.is_lifted(), place(ghost));
            }
            (5, _) => button(ViewportId::ROOT, s.from + vec2(1150.0, 60.0), false),
            (6, Some((_, id))) => {
                println!("  the arrangement says {:?} {:?}", self.demo.panes.layout().windows[0].at, self.demo.panes.layout().windows[0].size);
                send(id, Event::PointerMoved(pos2(150.0, 200.0)));
                send(id, Event::ModifiersChanged(Modifiers::CTRL));
                send(id, zoom(70.0));
            }
            (7, Some((_, id))) => {
                send(id, Event::ModifiersChanged(Modifiers::NONE));
                println!("  zoom {:?}", self.demo.panes.layout().follower(View::Structure).map(|p| p.zoom));
                shoot(id, "window");
                shoot(ViewportId::ROOT, "window-main");
            }
            // 9 is the rest: only what is asked for draws a frame.
            (10, Some((id, _))) => {
                self.demo.panes.edit(|l| {
                    let w = l.windows.iter_mut().find(|w| w.id == id).unwrap();
                    (w.at, w.size, w.on_top) = (w.at.map(|a| a + vec2(-300.0, 40.0)), vec2(420.0, 500.0), true);
                    true
                });
            }
            (11, _) => self.demo.run(ctx, Do::Undo),
            (12, Some((_, id))) => ctx.send_viewport_cmd_to(id, ViewportCommand::Close),
            (13, w) => println!("  windows left: {}, structure in window {:?}", w.is_some() as u8, self.demo.panes.layout().find(View::Structure.id()).map(|f| f.0)),
            (14, _) => {
                println!("  done");
                self.script = None;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            _ => {}
        }
    }
}

fn main() -> eframe::Result {
    let check = std::env::args().any(|a| a == "check");
    // Nothing is ever saved, and if it were it would not be where hexed keeps its own.
    let place = std::env::temp_dir().join("hexed-panes-example");
    let viewport = ViewportBuilder::default().with_title("hexed panes").with_inner_size([1000.0, 640.0]).with_decorations(!chrome::CUSTOM_FRAME).with_active(!check);
    let viewport = if check { viewport.with_position(pos2(60.0, 60.0)) } else { viewport };
    let options = eframe::NativeOptions { viewport, persist_window: false, persistence_path: Some(place), ..Default::default() };
    eframe::run_native(
        "hexed-panes-example",
        options,
        Box::new(move |cc| {
            theme::install(&cc.egui_ctx);
            let data = std::env::current_exe().and_then(std::fs::read).unwrap_or_default();
            let mut demo = Demo::new(Buffer::from_vec(data));
            demo.panes.quiet = check;
            let hands = Queue::default();
            if check {
                cc.egui_ctx.add_plugin(Hands(hands.clone()));
                // Wakes it after the rest, and makes sure that it ends.
                let ctx = cc.egui_ctx.clone();
                std::thread::spawn(move || {
                    for wait in [5450, 1200, 3000] {
                        std::thread::sleep(Duration::from_millis(wait));
                        ctx.request_repaint();
                    }
                    std::process::exit(3);
                });
            }
            let now = Instant::now();
            Ok(Box::new(Player { demo, script: check.then(|| Script { hands, start: now, step: 0, last: now, times: vec![], from: Pos2::ZERO }), ready: false }))
        }),
    )
}
