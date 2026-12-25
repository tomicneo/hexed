//! Several windows without a screen, for tests of what is moved between them.
#![allow(dead_code, reason = "each file uses a part")]
use eframe::egui::{self, Event, Id, Key, Modifiers, Pos2, Rect, Ui, Vec2, ViewportCommand, ViewportId, pos2, vec2};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

/// A desktop without a screen: it does with windows what the system and eframe do.
#[derive(Default)]
pub struct Desk {
    pub windows: BTreeMap<u64, Win>,
    /// The window with the keyboard.
    pub front: u64,
    pub time: f64,
    /// Windows made, and what each was asked for.
    pub log: Vec<(u64, String)>,
    /// Gets what each window shows, if somebody wants to see it.
    pub see: Option<Box<dyn FnMut(u64, egui::FullOutput)>>,
}

#[derive(Clone, Debug)]
pub struct Win {
    /// Pixels of the desktop.
    pub at: Pos2,
    pub size: Vec2,
    pub scale: f32,
    pub events: Vec<Event>,
    pub close: bool,
    pub shown: f64,
}

/// Two monitors, the right one with larger points.
pub fn scale_at(p: Pos2) -> f32 {
    if p.x >= 1920.0 { 1.5 } else { 1.0 }
}

pub struct Two<S> {
    pub ctx: egui::Context,
    pub demo: S,
    draw: fn(&mut S, &mut Ui),
    pub desk: Rc<RefCell<Desk>>,
}

/// The number of a window, from the id egui knows it by.
pub fn number(id: ViewportId) -> u64 {
    if id == ViewportId::ROOT { 0 } else { (1..3000).find(|n| ViewportId(Id::unique(("panes-window", *n))) == id).unwrap_or(9999) }
}

impl Desk {
    pub fn input(&mut self, w: u64, zoom: f32) -> egui::RawInput {
        let focused = self.front == w;
        let infos = |desk: &Desk| {
            let info = |(n, w): (&u64, &Win)| {
                let ppp = w.scale * zoom;
                let rect = Rect::from_min_size((w.at.to_vec2() / ppp).to_pos2(), w.size / ppp);
                let id = if *n == 0 { ViewportId::ROOT } else { ViewportId(Id::unique(("panes-window", *n))) };
                (
                    id,
                    egui::ViewportInfo {
                        inner_rect: Some(rect),
                        outer_rect: Some(rect),
                        native_pixels_per_point: Some(w.scale),
                        focused: Some(desk.front == *n),
                        events: if w.close { vec![egui::ViewportEvent::Close] } else { vec![] },
                        ..Default::default()
                    },
                )
            };
            desk.windows.iter().map(info).collect()
        };
        let viewports = infos(self);
        let me = self.windows.get_mut(&w).unwrap();
        me.shown = self.time;
        egui::RawInput {
            viewport_id: if w == 0 { ViewportId::ROOT } else { ViewportId(Id::unique(("panes-window", w))) },
            viewports,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, me.size / (me.scale * zoom))),
            time: Some(self.time),
            events: std::mem::take(&mut me.events),
            focused,
            ..Default::default()
        }
    }

    pub fn output(&mut self, w: u64, out: egui::FullOutput, zoom: f32) {
        for (id, v) in &out.viewport_output {
            let n = number(*id);
            for c in &v.commands {
                self.log.push((n, format!("{c:?}")));
                if *c == ViewportCommand::Focus {
                    self.front = n;
                }
                let Some(w) = self.windows.get_mut(&n) else { continue };
                match c {
                    ViewportCommand::OuterPosition(p) => {
                        w.at = (p.to_vec2() * w.scale * zoom).to_pos2();
                        w.scale = scale_at(w.at);
                    }
                    ViewportCommand::InnerSize(s) => w.size = *s * w.scale * zoom,
                    ViewportCommand::Close => w.close = true,
                    _ => {}
                }
            }
        }
        match &mut self.see {
            Some(see) => see(w, out),
            None => out.drop_without_applying_deltas(),
        }
    }
}

impl<S> Two<S> {
    /// `demo` and what draws it, in a window of 1400 by 900 points.
    pub fn over(ctx: egui::Context, demo: S, draw: fn(&mut S, &mut Ui)) -> Self {
        let desk = Rc::new(RefCell::new(Desk::default()));
        desk.borrow_mut().windows.insert(0, Win { at: pos2(100.0, 50.0), size: vec2(1400.0, 900.0), scale: 1.0, events: vec![], close: false, shown: 0.0 });
        ctx.set_embed_viewports(false);
        let d = desk.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut v| {
            let n = number(v.ids.this);
            let input = {
                let mut d = d.borrow_mut();
                let new = !d.windows.contains_key(&n);
                if new {
                    let size = v.builder.inner_size.unwrap();
                    // The system reads the first place in points of the main monitor.
                    let at = v.builder.position.unwrap_or(pos2(200.0, 200.0));
                    let scale = scale_at(at);
                    d.windows.insert(n, Win { at, size: size * scale, scale, events: vec![], close: false, shown: 0.0 });
                    d.log.push((n, "made".into()));
                    if n != 9999 {
                        d.front = n;
                    }
                }
                if n == 9999 {
                    d.windows.get_mut(&n).unwrap().at = v.builder.position.unwrap();
                }
                if v.builder.window_level == Some(egui::WindowLevel::AlwaysOnTop) && !d.log.iter().any(|l| l.0 == n && l.1 == "on top") {
                    d.log.push((n, "on top".into()));
                }
                d.input(n, ctx.zoom_factor())
            };
            let out = ctx.run_ui(input, |ui| (v.viewport_ui_cb)(ui));
            d.borrow_mut().output(n, out, ctx.zoom_factor());
        });
        Self { ctx, demo, draw, desk }
    }

    pub fn step(&mut self, n: usize) {
        for _ in 0..n {
            let zoom = self.ctx.zoom_factor();
            let input = {
                let mut d = self.desk.borrow_mut();
                d.time += 1.0 / 60.0;
                d.input(0, zoom)
            };
            let out = self.ctx.run_ui(input, |ui| (self.draw)(&mut self.demo, ui));
            let mut d = self.desk.borrow_mut();
            d.output(0, out, self.ctx.zoom_factor());
            // A window that was not shown is gone.
            let now = d.time;
            d.windows.retain(|_, w| w.shown == now);
            if !d.windows.contains_key(&d.front) {
                d.front = 0;
            }
        }
    }

    /// Something at a point of the desktop, told to the window that has the pointer.
    pub fn tell(&mut self, w: u64, at: Pos2, event: impl Fn(Pos2) -> Event) {
        let zoom = self.ctx.zoom_factor();
        {
            let mut d = self.desk.borrow_mut();
            let win = d.windows.get_mut(&w).unwrap();
            let p = ((at - win.at) / (win.scale * zoom)).to_pos2();
            win.events.push(Event::PointerMoved(p));
            win.events.push(event(p));
        }
        self.step(1);
    }

    pub fn mouse(&mut self, w: u64, at: Pos2, pressed: bool) {
        if pressed {
            self.desk.borrow_mut().front = w;
        }
        self.tell(w, at, |pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }

    /// The window keeps the pointer from the press to the release.
    pub fn drag(&mut self, w: u64, from: Pos2, to: Pos2) {
        self.tell(w, from, Event::PointerMoved);
        self.step(2);
        self.mouse(w, from, true);
        for i in 1..=8 {
            self.tell(w, from + (to - from) * i as f32 / 8.0, Event::PointerMoved);
        }
        self.step(20);
    }

    pub fn click(&mut self, w: u64, at: Pos2) {
        self.tell(w, at, Event::PointerMoved);
        self.step(2);
        self.mouse(w, at, true);
        self.mouse(w, at, false);
        self.step(20);
    }

    pub fn key(&mut self, w: u64, modifiers: Modifiers, key: Key) {
        for pressed in [true, false] {
            let mut d = self.desk.borrow_mut();
            let win = d.windows.get_mut(&w).unwrap();
            win.events.push(Event::ModifiersChanged(if pressed { modifiers } else { Modifiers::NONE }));
            win.events.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
            drop(d);
            self.step(1);
        }
        self.step(20);
    }

    /// A point of the main window or another on the desktop.
    pub fn on(&self, w: u64, p: Pos2) -> Pos2 {
        let d = self.desk.borrow();
        let w = &d.windows[&w];
        w.at + p.to_vec2() * w.scale * self.ctx.zoom_factor()
    }
    pub fn win(&self, w: u64) -> Win {
        self.desk.borrow().windows[&w].clone()
    }
    pub fn others(&self) -> Vec<u64> {
        self.desk.borrow().windows.keys().copied().filter(|w| *w != 0).collect()
    }
}
