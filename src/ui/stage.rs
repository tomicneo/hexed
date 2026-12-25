//! The background behind the interface. Views say where they have room for it and where things are;
//! `finish` puts that together once a window is drawn, and decides whether another frame is needed. The
//! shader of the theme then draws it, but only if something about it changed.
use super::{
    App, anim,
    moments::{self, Moment, State},
    theme::{self, *},
    themes::{World, skin::{NONE, Skin}},
};
use eframe::{
    CreationContext,
    egui::{self, ColorImage, Context, Id, LayerId, Order, Painter, Pos2, Rect, Shape, Ui, ViewportId},
    egui_wgpu::{self, CallbackResources, CallbackTrait, ScreenDescriptor},
    wgpu,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

/// Where a view has nothing to say, so that the background may come through. A theme says how much.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Room {
    Start,
    /// A pane or panel with nothing in it.
    Empty,
    /// Beside and below the bytes.
    Margin,
    /// Along the map of the file.
    Strip,
    Dialog,
    /// Text in the middle of the room before it.
    Quiet,
}

/// Something that events happen at.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Caret,
    /// The next instruction.
    Next,
    /// What the pointer or the caret leads to.
    Target,
    Breakpoint,
    Match,
    Tab,
    /// The large mark of the start screen.
    Mark,
    /// The map of the file, where it is drawn or a theme hangs one of its own.
    Map,
}

pub enum Scene {
    Wgsl(Wgsl),
    /// A theme with a plugin and pipelines of its own. `tell` is called once a frame, with its strength and
    /// how much of it is there in the first two weights. `card` draws its card in the picker.
    Own { install: fn(&Context, wgpu::TextureFormat), tell: fn(&App, &Context, &Frame, &[(Place, Rect)]), card: fn(&Painter, Rect, &Skin, Id, f32) },
}

pub struct Wgsl {
    /// Comes behind `common.wgsl`, which says what has to be in it.
    pub source: &'static str,
    pub bake: Option<Bake>,
    /// A small table worked out on the processor.
    pub picture: Option<fn() -> ColorImage>,
    /// Pixels of the picture for one of the window, 1 or less.
    pub scale: f32,
    /// How fast its own time goes. 0 stands still.
    pub ambient: fn(State) -> f32,
    /// The time at which it is most beautiful, for when nothing moves.
    pub still: f32,
    /// How much of it is let through, by `Room`.
    pub rooms: [f32; 6],
    /// The same for moments behind everything else.
    pub dense: f32,
    /// Seconds a moment is seen; 0 for one that the shader does not know.
    pub lasts: fn(Moment) -> f32,
    /// Seconds it goes on moving after the caret, the pointer or another place has moved.
    pub lingers: f32,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Bake {
    Fixed(u32),
    Window,
}

pub const ROOMS: usize = 24;
/// Width of the picture of the file.
const STRIP: usize = 512;
/// Seconds without input after which it settles, and how long that takes.
const AWAKE: f64 = 20.0;
const SETTLES: f32 = 3.0;
/// From this weight on a room is worth moving for.
const LIVELY: f32 = 0.5;
const AWAY: [f32; 2] = [-1e4, -1e4];

/// What a shader gets, field by field as in `common.wgsl`.
#[derive(Clone, PartialEq, Debug)]
pub struct Frame {
    pub size: [f32; 2],
    pub scale: f32,
    pub tau: f32,
    pub pointer: [f32; 2],
    pub caret: [f32; 2],
    pub scroll: f32,
    pub speed: f32,
    pub state: f32,
    pub since: f32,
    pub energy: f32,
    pub amount: f32,
    pub light: f32,
    pub foreign: f32,
    pub file: f32,
    pub steps: f32,
    pub still: f32,
    pub over: f32,
    /// Ground, ink, both ends of the accent and the limit.
    pub colors: [[f32; 4]; 5],
    pub dense: [f32; 4],
    pub events: [[f32; 8]; moments::MOST],
    pub rooms: [[f32; 4]; ROOMS],
    pub weights: [f32; ROOMS],
    pub own: [[f32; 4]; 32],
    /// The picture of the file, for `feed`. The shader has it as a texture.
    pub strip: Arc<[u8]>,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            size: [0.0; 2],
            scale: 1.0,
            tau: 0.0,
            pointer: AWAY,
            caret: AWAY,
            scroll: 0.0,
            speed: 0.0,
            state: 0.0,
            since: 0.0,
            energy: 0.0,
            amount: 1.0,
            light: 0.0,
            foreign: 0.0,
            file: 0.0,
            steps: 0.0,
            still: 0.0,
            over: 0.0,
            colors: [[0.0; 4]; 5],
            dense: [0.0; 4],
            events: [[0.0; 8]; moments::MOST],
            rooms: [[0.0; 4]; ROOMS],
            weights: [-1.0; ROOMS],
            own: [[0.0; 4]; 32],
            strip: Arc::default(),
        }
    }
}

impl Frame {
    pub fn set_colors(&mut self) {
        self.colors = [BG(), TEXT(), A0(), A1(), LIMIT()].map(|c| c.to_normalized_gamma_f32());
        self.light = theme::is_light(&Role::ALL.map(role)) as u8 as f32;
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(2048);
        let mut put = |all: &[f32]| out.extend(all.iter().flat_map(|v| v.to_le_bytes()));
        put(&self.size);
        put(&[self.scale, self.tau]);
        put(&self.pointer);
        put(&self.caret);
        put(&[self.scroll, self.speed, self.state, self.since, self.energy, self.amount, self.light, self.foreign, self.file, self.steps, self.still, self.over]);
        put(self.colors.as_flattened());
        put(&self.dense);
        put(self.events.as_flattened());
        put(self.rooms.as_flattened());
        put(&self.weights);
        put(self.own.as_flattened());
        out
    }
}

/// The picture of the file, 512 by 2 pixels, and what it was made from.
#[derive(Default)]
struct Strip {
    key: (u64, u64, usize, usize, usize, u64, bool),
    pixels: Arc<[u8]>,
}

/// What the callback draws.
struct Shot {
    world: &'static dyn World,
    frame: Frame,
    strip: Arc<Strip>,
    /// 0 to 1, while one background makes way for another.
    alpha: f32,
}

/// The stage of one window.
struct Stage {
    rooms: Vec<(Rect, Room)>,
    places: Vec<(Place, Rect)>,
    /// Where the events are, which is settled when they are first seen here.
    events: Vec<(moments::Happened, Pos2, Pos2)>,
    /// Where the caret was a frame ago, for jumps.
    caret: Option<Pos2>,
    /// Where everything was, and when that last changed.
    before: (Vec<(Place, Rect)>, Option<Pos2>),
    moved: f64,
    /// When the last frame was.
    time: f64,
    pointer: Option<Pos2>,
    tau: f64,
    /// How much of its own time still goes by, 0 to 1.
    going: f32,
    touched: f64,
    scroll: f64,
    speed: f32,
    shot: Arc<Mutex<Option<Shot>>>,
    /// The same behind a dialog.
    over: Arc<Mutex<Option<Shot>>>,
}

type Shared = Arc<Mutex<Stage>>;

fn stage(ctx: &Context) -> Shared {
    let id = Id::unique(("stage", ctx.viewport_id()));
    let new = || {
        let touched = ctx.input(|i| i.time);
        Arc::new(Mutex::new(Stage { rooms: vec![], places: vec![], events: vec![], caret: None, before: (vec![], None), moved: -1e4, time: touched, pointer: None, tau: 0.0, going: 0.0, touched, scroll: 0.0, speed: 0.0, shot: Default::default(), over: Default::default() }))
    };
    if let Some(s) = ctx.data(|d| d.get_temp::<Shared>(id)) {
        return s;
    }
    let s = new();
    ctx.data_mut(|d| d.insert_temp(id, s.clone()));
    s
}

fn format(ctx: &Context) -> Option<wgpu::TextureFormat> {
    ctx.data(|d| d.get_temp(Id::unique("stage-format")))
}

/// Without a graphics card that egui knows of there is no background.
pub fn install(cc: &CreationContext) {
    if let Some(r) = &cc.wgpu_render_state {
        cc.egui_ctx.data_mut(|d| d.insert_temp(Id::unique("stage-format"), r.target_format));
        for w in super::themes::ALL {
            if let Scene::Own { install, .. } = &w.spec().scene {
                install(&cc.egui_ctx, r.target_format);
            }
        }
    }
}

/// The scene that is behind everything now, how strong, and how much of it is there: while the theme
/// changes the old one goes first, then the new one comes.
fn scene(ctx: &Context) -> Option<(&'static dyn World, f32, f32, f32)> {
    let (from, to, done) = theme::change(ctx)?;
    let same = |s: &Skin| s.scene.map(|w| w.spec().key).unwrap_or(NONE);
    let (skin, alpha) = if same(&from) == same(&to) || done >= 1.0 { (to, 1.0) } else if done < 0.5 { (from, 1.0 - 2.0 * done) } else { (to, 2.0 * done - 1.0) };
    let foreign = skin.scene.is_some_and(|w| w.spec().key != skin.world.spec().key);
    let paper = skin.scene.is_some_and(|w| theme::is_light(&w.spec().roles));
    Some((skin.scene?, skin.strength, if foreign { 1.0 + paper as u8 as f32 } else { 0.0 }, alpha))
}

/// Whether the map of the file is drawn as usual. A background may have one of its own.
pub fn map(ctx: &Context) -> bool {
    scene(ctx).is_none_or(|(world, strength, ..)| strength == 0.0 || world.map())
}

/// Right after the window was filled, so that everything else is drawn over it.
pub fn back(ui: &Ui, rect: Rect) {
    let ctx = ui.ctx();
    let s = stage(ctx);
    let mut s = s.lock().unwrap();
    s.rooms.clear();
    s.places.clear();
    *s.shot.lock().unwrap() = None;
    *s.over.lock().unwrap() = None;
    if let Some(format) = format(ctx) {
        ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, Paint { window: (ctx.viewport_id(), false), format, shot: s.shot.clone() }));
    }
}

/// Lets the background through in `rect`.
pub fn room(ui: &Ui, rect: Rect, kind: Room) {
    let ctx = ui.ctx();
    let rect = ctx.layer_transform_to_global(ui.layer_id()).unwrap_or_default() * rect.intersect(ui.clip_rect());
    let s = stage(ctx);
    let mut s = s.lock().unwrap();
    if rect.width() > 1.0 && rect.height() > 1.0 && s.rooms.len() < ROOMS {
        s.rooms.push((rect, kind));
    }
}

/// The background blends into this over 24 points, so the text gets as much around it.
pub fn quiet(ui: &Ui, text: Rect) {
    room(ui, text.expand(24.0), Room::Quiet);
}

/// Says where something is that events happen at.
pub fn place(ui: &Ui, what: Place, rect: Rect) {
    let ctx = ui.ctx();
    // What is scrolled out of its view is at the edge of it, and not below what lies there.
    // In a pane without any room there is no place.
    let clip = ui.clip_rect();
    if !clip.is_positive() {
        return;
    }
    let rect = rect.translate(clip.clamp(rect.center()) - rect.center());
    let rect = ctx.layer_transform_to_global(ui.layer_id()).unwrap_or_default() * rect;
    stage(ctx).lock().unwrap().places.push((what, rect));
}

/// The pointer is on something that leads to this byte of a file.
pub fn aim(ctx: &Context, doc: u64, at: u64) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(Id::unique("stage-aim"), (pass, doc, at)));
}

/// The byte that something in this pass or the one before leads to.
pub fn aimed(ctx: &Context, doc: u64) -> Option<u64> {
    let (pass, d, at) = ctx.data(|d| d.get_temp::<(u64, u64, u64)>(Id::unique("stage-aim")))?;
    (d == doc && pass + 1 >= ctx.cumulative_pass_nr()).then_some(at)
}

/// Behind a dialog: everything recedes, and the background comes through a little. `t` is how far the
/// dialog is open. Its own backdrop only has to catch clicks.
pub fn scrim(ctx: &Context, t: f32) {
    let layer = LayerId::new(Order::Middle, Id::unique("scrim"));
    ctx.move_to_top(layer);
    let p = Painter::new(ctx.clone(), layer, ctx.content_rect());
    p.rect_filled(ctx.content_rect(), 0.0, fade(SCRIM(), t));
    let s = stage(ctx);
    let mut s = s.lock().unwrap();
    s.rooms.push((ctx.content_rect(), Room::Dialog));
    if let Some(format) = format(ctx) {
        p.add(Shape::Callback(egui_wgpu::Callback::new_paint_callback(ctx.content_rect(), Paint { window: (ctx.viewport_id(), true), format, shot: s.over.clone() })));
    }
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Last thing in a window.
pub fn finish(app: Option<&App>, ctx: &Context) {
    let shared = stage(ctx);
    let mut s = shared.lock().unwrap();
    let Some((world, strength, foreign, alpha)) = scene(ctx) else { return };
    let (now, focused, seen, touched, pointer) = ctx.input(|i| {
        let v = i.viewport();
        (i.time, i.focused, v.visible().unwrap_or(true), !i.events.is_empty() || i.pointer.is_moving(), i.pointer.latest_pos())
    });
    // Not egui's, which takes a frame that was asked for later for one that comes right after the last.
    let dt = (now - s.time).clamp(0.0, 0.1) as f32;
    s.time = now;
    let still = anim::reduced();
    if touched {
        s.touched = now;
    }

    // ---- What there is to know of the file
    let rect = ctx.content_rect();
    let caret = s.places.iter().rev().find(|p| p.0 == Place::Caret).map(|p| p.1.center());
    let mut f = Frame { size: rect.size().into(), scale: ctx.pixels_per_point(), foreign, amount: anim::amount(), still: still as u8 as f32, ..Default::default() };
    f.set_colors();
    let strip = with_file(app, ctx, &mut f);
    if let Some(d) = app.and_then(|a| a.docs.get(a.active)) {
        let speed = (d.view.scroll - s.scroll).abs() as f32 / dt.max(0.001);
        s.scroll = d.view.scroll;
        s.speed += (speed.min(200.0) - s.speed) * (1.0 - (-10.0 * dt).exp());
        if s.speed < 0.05 || still {
            s.speed = 0.0;
        }
    }
    let (state, since) = moments::state(ctx);
    f.state = state as u8 as f32;

    let Scene::Wgsl(scene) = &world.spec().scene else {
        s.caret = caret;
        if let (Scene::Own { tell, .. }, Some(app)) = (&world.spec().scene, app) {
            (f.pointer, f.caret, f.speed) = (pointer.map_or(AWAY, Into::into), caret.map_or(AWAY, Into::into), s.speed);
            (f.weights[0], f.weights[1]) = (strength, alpha);
            tell(app, ctx, &f, &s.places);
        }
        return;
    };

    // ---- Rooms
    let weight = |r: Room| scene.rooms[r as usize] * strength;
    let mut around = 0.0;
    let rooms = s.rooms.iter().filter(|r| r.1 != Room::Dialog).map(|&(r, kind)| {
        // Text in a room never lets through more than the room it is in.
        around = if kind == Room::Quiet { weight(kind).min(around) } else { weight(kind) };
        (r, around)
    });
    let rooms: Vec<(Rect, f32)> = rooms.collect();
    let most = rooms.iter().map(|r| r.1).fold(0.0, f32::max);
    let roomy = s.rooms.iter().any(|r| !matches!(r.1, Room::Dialog | Room::Quiet) && scene.rooms[r.1 as usize] >= LIVELY);
    let dialog = s.rooms.iter().any(|r| r.1 == Room::Dialog);
    let shown = most > 0.0 || dialog && weight(Room::Dialog) > 0.0;

    // ---- What happened, and where
    let alive = moments::alive(ctx);
    let center = rect.center();
    let events = alive.into_iter().filter(|h| (now - h.last) < (scene.lasts)(h.what) as f64).map(|h| {
        if let Some(e) = s.events.iter().find(|e| e.0.number == h.number) {
            return (h, e.1, e.2);
        }
        let of = |all: &[Place]| all.iter().find_map(|k| s.places.iter().find(|p| p.0 == *k)).map(|p| rect.clamp(p.1.center()));
        let at = match h.what {
            Moment::Open(_) | Moment::Learn => None,
            Moment::Edit | Moment::Jump => of(&[Place::Caret]),
            Moment::Save | Moment::Fail => of(&[Place::Tab]),
            Moment::Search(_) => of(&[Place::Match]),
            _ => of(&[Place::Next, Place::Caret]),
        };
        (h, at.unwrap_or(center), s.caret.unwrap_or(center))
    });
    s.events = events.collect();
    s.caret = caret;
    // Behind a view full of text nothing is shown by some themes, so then nothing has to be drawn either.
    let busy = !s.events.is_empty() && (shown || scene.dense > 0.0) && !still && seen;

    // ---- Its own time
    let speed = (scene.ambient)(state);
    let lively = focused && seen && !still && speed != 0.0 && strength > 0.0 && roomy && now - s.touched < AWAKE;
    s.going = if lively { (s.going + dt / 0.4).min(1.0) } else if !focused || !seen || still || most == 0.0 { 0.0 } else { (s.going - dt / SETTLES).max(0.0) };
    s.tau += (dt * speed * smooth(s.going) * anim::amount()) as f64;

    // The pointer pulls its light along.
    let at = pointer.filter(|p| rect.contains(*p) && focused && !still);
    s.pointer = match (s.pointer, at) {
        (Some(old), Some(p)) if old.distance(p) > 0.5 => Some(old + (p - old) * (1.0 - (-10.0 * dt).exp())),
        (_, p) => p,
    };
    let places = (s.places.clone(), at);
    if places != s.before {
        (s.before, s.moved) = (places, now);
    }
    let lingers = shown && focused && !still && now - s.moved < scene.lingers as f64;
    let follows = lingers || shown && (s.speed > 0.0 || at.zip(s.pointer).is_some_and(|(a, b)| a.distance(b) > 0.5));

    if busy || follows {
        ctx.request_repaint();
    } else if s.going > 0.0 {
        ctx.request_repaint_after(Duration::from_millis(33));
    }
    if !shown && !busy {
        return;
    }

    // ---- The frame
    f.tau = if still { scene.still } else { scene.still + s.tau as f32 };
    f.pointer = s.pointer.map_or(AWAY, Into::into);
    f.caret = caret.map_or(AWAY, Into::into);
    f.speed = s.speed;
    // Only as long as something moves anyway, or the same picture would be drawn again and again.
    f.since = if state == State::Crashed { (now - since).min(moments::LASTS) as f32 } else if busy || follows || s.going > 0.0 { (now - since) as f32 } else { 1e3 };
    f.dense[0] = if busy { scene.dense * strength } else { 0.0 };
    for (to, (h, at, from)) in f.events.iter_mut().zip(&s.events) {
        let age = (now - h.began) as f32;
        *to = [at.x, at.y, from.x, from.y, h.what.number() as f32, age, 1.0, h.what.progress()];
        f.energy = (f.energy + (-age / 0.8).exp()).min(1.5);
    }
    let set = |f: &mut Frame, rooms: &[(Rect, f32)]| {
        f.weights = [-1.0; ROOMS];
        for (i, (r, w)) in rooms.iter().enumerate().take(ROOMS) {
            f.rooms[i] = [r.left(), r.top(), r.right(), r.bottom()];
            f.weights[i] = *w;
        }
    };
    let strip = strip.unwrap_or_else(|| empty(ctx));
    f.strip = strip.pixels.clone();
    set(&mut f, &rooms);
    let mut own = [[0.0; 4]; 32];
    world.feed(ctx, &f, &s.places, &mut own);
    f.own = own;
    if dialog && weight(Room::Dialog) > 0.0 {
        let mut f = Frame { over: 1.0, ..f.clone() };
        set(&mut f, &[(rect, weight(Room::Dialog))]);
        *s.over.lock().unwrap() = Some(Shot { world, frame: f, strip: strip.clone(), alpha });
    }
    if most > 0.0 || busy && scene.dense > 0.0 {
        *s.shot.lock().unwrap() = Some(Shot { world, frame: f, strip, alpha });
    }
}

/// The picture of no file. Always the same one, or everything would be drawn again.
fn empty(ctx: &Context) -> Arc<Strip> {
    ctx.data_mut(|d| d.get_temp_mut_or_insert_with(Id::unique("stage-no-strip"), || Arc::new(Strip { pixels: vec![0; STRIP * 2 * 4].into(), ..Default::default() })).clone())
}

/// Fills in what the open file says, and gives its picture.
fn with_file(app: Option<&App>, ctx: &Context, f: &mut Frame) -> Option<Arc<Strip>> {
    let id = Id::unique("stage-strip");
    let Some(app) = app else { return ctx.data(|d| d.get_temp(id)) };
    let d = app.docs.get(app.active)?;
    let buckets = &d.overview.buckets;
    let (len, rows) = (d.len(), (d.len() / d.view.cols.max(1)) as f64);
    f.scroll = if rows > 0.0 { (d.view.scroll / rows).clamp(0.0, 1.0) as f32 } else { 0.0 };
    f.file = !buckets.is_empty() as u8 as f32;
    f.steps = app.debug.look().recording.map_or(0.0, |r| r.len() as f32);
    let changed = d.live.as_ref().map_or(&d.differs, |l| &l.changed);
    let ran = d.rows.ran.1.clone();
    let dirty = d.buffer.dirty();
    let key = (d.id, d.revision + d.buffer.generation, buckets.len(), d.search.matches.len(), changed.len(), ran.len() as u64, dirty);
    let old = ctx.data(|d| d.get_temp::<Arc<Strip>>(id));
    if let Some(s) = old.filter(|s| s.key == key) {
        return Some(s);
    }
    let mut pixels = vec![0u8; STRIP * 2 * 4];
    let (file, seen) = pixels.split_at_mut(STRIP * 4);
    if !buckets.is_empty() {
        for (i, px) in file.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let b = &buckets[i * buckets.len() / STRIP];
            *px = [b.entropy, b.zero, b.ascii, b.high].map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
        }
    }
    let mut mark = |channel: usize, start: u64, end: u64, value: u8| {
        if len > 0 && start < len {
            let at = |p: u64| (p as u128 * STRIP as u128 / len as u128) as usize;
            for i in at(start)..=at(end.clamp(start + 1, len) - 1).min(STRIP - 1) {
                seen[i * 4 + channel] = value;
            }
        }
    };
    ran.iter().for_each(|r| mark(0, r.start, r.end, 255));
    if dirty {
        d.buffer.view().written().for_each(|r| mark(1, r.start, r.end, 128));
    }
    changed.iter().for_each(|r| mark(1, r.start, r.end, 255));
    d.search.matches.iter().for_each(|m| mark(2, m.start, m.end(), 255));
    for (i, s) in d.image.iter().flat_map(|i| &i.sections).enumerate() {
        mark(3, s.range().start, s.range().end, (i % 255 + 1) as u8);
    }
    let s = Arc::new(Strip { key, pixels: pixels.into() });
    ctx.data_mut(|d| d.insert_temp(id, s.clone()));
    Some(s)
}

/// Whether there is anybody to move for.
pub fn awake(ctx: &Context) -> bool {
    let (now, focused, seen) = ctx.input(|i| (i.time, i.focused, i.viewport().visible().unwrap_or(true)));
    focused && seen && !anim::reduced() && now - stage(ctx).lock().unwrap().touched < AWAKE
}

/// A card of the picker: the scene of `skin` in `rect`, which has moved on by `tau`.
pub fn sample(p: &Painter, rect: Rect, skin: &Skin, id: Id, tau: f32) {
    let Some(world) = skin.scene else { return };
    let scene = match &world.spec().scene {
        Scene::Wgsl(s) => s,
        Scene::Own { card, .. } => return card(p, rect, skin, id, tau),
    };
    let foreign = world.spec().key != skin.world.spec().key;
    let mut f = Frame { size: rect.size().into(), scale: p.pixels_per_point(), tau: scene.still + tau * (scene.ambient)(State::None), foreign: if foreign { 1.0 + theme::is_light(&world.spec().roles) as u8 as f32 } else { 0.0 }, still: (tau == 0.0) as u8 as f32, ..Default::default() };
    f.set_colors();
    (f.rooms[0], f.weights[0]) = ([0.0, 0.0, rect.width(), rect.height()], 0.5 * skin.strength);
    draw(p, rect, world, f, id);
}

/// Draws a scene somewhere, in place of a window that shows the start screen.
pub fn draw(p: &Painter, rect: Rect, world: &'static dyn World, mut frame: Frame, id: Id) {
    let Some(format) = format(p.ctx()) else { return };
    let mut own = [[0.0; 4]; 32];
    world.feed(p.ctx(), &frame, &[(Place::Mark, rect)], &mut own);
    frame.own = own;
    let shot = Arc::new(Mutex::new(Some(Shot { world, frame, strip: empty(p.ctx()), alpha: p.opacity() })));
    p.add(egui_wgpu::Callback::new_paint_callback(rect, Paint { window: (ViewportId(id), false), format, shot }));
}

// ------------------------------------------------- On the graphics card

struct Paint {
    window: (ViewportId, bool),
    format: wgpu::TextureFormat,
    shot: Arc<Mutex<Option<Shot>>>,
}

struct Pipelines {
    paint: wgpu::RenderPipeline,
    baked: Option<[wgpu::TextureView; 2]>,
    bake: Option<wgpu::RenderPipeline>,
    picture: wgpu::TextureView,
}

/// The picture of a window, and what it was drawn from.
struct Picture {
    size: [u32; 2],
    view: wgpu::TextureView,
    copy: wgpu::BindGroup,
    alpha: wgpu::Buffer,
    drawn: Option<Drawn>,
    baked: Option<(&'static str, [wgpu::TextureView; 2])>,
    /// Frames since it was last asked for.
    idle: u32,
}

struct Drawn {
    scene: &'static str,
    frame: Vec<u8>,
    strip: Arc<Strip>,
}

/// All that the backgrounds keep on the graphics card.
struct Card {
    layout: wgpu::BindGroupLayout,
    copy: wgpu::RenderPipeline,
    copy_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    frame: wgpu::Buffer,
    nothing: wgpu::TextureView,
    strip: wgpu::Texture,
    /// `None` for a shader that did not compile.
    scenes: HashMap<&'static str, Option<Pipelines>>,
    pictures: HashMap<(ViewportId, bool), Picture>,
}

const LIGHT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const COPY: &str = "
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var near: sampler;
@group(0) @binding(2) var<uniform> how: vec4f;  // alpha, and 1 for a target that wants linear light
struct Out { @builtin(position) at: vec4f, @location(0) uv: vec2f }
@vertex fn whole(@builtin(vertex_index) i: u32) -> Out {
  let p = vec2f(f32(i & 1u) * 2.0, f32(i >> 1u) * 2.0);
  return Out(vec4f(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0), p);
}
@fragment fn copy(o: Out) -> @location(0) vec4f {
  var c = textureSampleLevel(image, near, o.uv, 0.0);
  if how.y > 0.5 { c = vec4f(select(pow((c.rgb + 0.055) / 1.055, vec3f(2.4)), c.rgb / 12.92, c.rgb <= vec3f(0.04045)), c.a); }
  return c * how.x;
}";

fn target(device: &wgpu::Device, size: [u32; 2]) -> wgpu::TextureView {
    let size = wgpu::Extent3d { width: size[0].max(1), height: size[1].max(1), depth_or_array_layers: 1 };
    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
    let t = device.create_texture(&wgpu::TextureDescriptor { label: Some("stage"), size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: LIGHT, usage, view_formats: &[] });
    t.create_view(&Default::default())
}

fn texture(device: &wgpu::Device, queue: &wgpu::Queue, size: [u32; 2], pixels: &[u8]) -> wgpu::Texture {
    let extent = wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 };
    let usage = wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::TEXTURE_BINDING;
    let t = device.create_texture(&wgpu::TextureDescriptor { label: Some("stage"), size: extent, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm, usage, view_formats: &[] });
    write(queue, &t, size, pixels);
    t
}

fn write(queue: &wgpu::Queue, t: &wgpu::Texture, size: [u32; 2], pixels: &[u8]) {
    let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size[0] * 4), rows_per_image: None };
    queue.write_texture(t.as_image_copy(), pixels, layout, wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 });
}

fn pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, module: &wgpu::ShaderModule, fragment: &str, targets: &[Option<wgpu::ColorTargetState>]) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("stage"), bind_group_layouts: &[Some(layout)], immediate_size: 0 });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("stage"),
        layout: Some(&layout),
        vertex: wgpu::VertexState { module, entry_point: Some("whole"), compilation_options: Default::default(), buffers: &[] },
        fragment: Some(wgpu::FragmentState { module, entry_point: Some(fragment), compilation_options: Default::default(), targets }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn module(device: &wgpu::Device, source: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("stage"), source: wgpu::ShaderSource::Wgsl(source.into()) })
}

/// The whole shader of a scene.
pub fn source(s: &Wgsl) -> String {
    format!("{}{}{}", include_str!("themes/common.wgsl"), s.source, if s.bake.is_some() { BAKE } else { "" })
}
const BAKE: &str = "\n@fragment fn bake_all(@builtin(position) at: vec4f) -> Baked { return bake(at.xy); }\n";

impl Card {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        use wgpu::{BindingType, BufferBindingType, SamplerBindingType, ShaderStages, TextureSampleType, TextureViewDimension};
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry { binding, visibility: ShaderStages::FRAGMENT, ty, count: None };
        let image = BindingType::Texture { sample_type: TextureSampleType::Float { filterable: true }, view_dimension: TextureViewDimension::D2, multisampled: false };
        let uniform = BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None };
        let sampler = BindingType::Sampler(SamplerBindingType::Filtering);
        let layout = |entries: &[wgpu::BindGroupLayoutEntry]| device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("stage"), entries });
        let copy_layout = layout(&[entry(0, image), entry(1, sampler), entry(2, uniform)]);
        let blend = wgpu::ColorTargetState { format, blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING), write_mask: wgpu::ColorWrites::ALL };
        let filter = wgpu::FilterMode::Linear;
        Self {
            layout: layout(&[entry(0, uniform), entry(1, sampler), entry(2, image), entry(3, image), entry(4, image), entry(5, image)]),
            copy: pipeline(device, &copy_layout, &module(device, COPY), "copy", &[Some(blend)]),
            copy_layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor { label: Some("stage"), mag_filter: filter, min_filter: filter, ..Default::default() }),
            frame: device.create_buffer(&wgpu::BufferDescriptor { label: Some("stage"), size: Frame::default().bytes().len() as u64, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false }),
            nothing: texture(device, queue, [1, 1], &[0; 4]).create_view(&Default::default()),
            strip: texture(device, queue, [STRIP as u32, 2], &[0; STRIP * 2 * 4]),
            scenes: HashMap::new(),
            pictures: HashMap::new(),
        }
    }

    fn scene(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, key: &'static str, s: &Wgsl) -> Option<&Pipelines> {
        self.scenes.entry(key).or_insert_with(|| {
            // A mistake in a shader must cost no more than the background.
            let errors = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let module = module(device, &source(s));
            let plain = |format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL });
            let paint = pipeline(device, &self.layout, &module, "paint", &[plain(LIGHT)]);
            let bake = s.bake.map(|_| pipeline(device, &self.layout, &module, "bake_all", &[plain(LIGHT), plain(LIGHT)]));
            if let Some(e) = wrong(errors) {
                eprintln!("The background {key} does not work: {e}");
                return None;
            }
            let picture = s.picture.map_or(self.nothing.clone(), |make| {
                let image = make();
                let pixels: Vec<u8> = image.pixels().iter().flat_map(|c| c.to_array()).collect();
                texture(device, queue, image.resolution().map(|n| n as u32), &pixels).create_view(&Default::default())
            });
            Some(Pipelines { paint, baked: None, bake, picture })
        });
        self.scenes[key].as_ref()
    }

    fn picture(&mut self, device: &wgpu::Device, window: (ViewportId, bool), size: [u32; 2]) -> &mut Picture {
        if self.pictures.get(&window).is_none_or(|p| p.size != size) {
            let view = target(device, size);
            let alpha = device.create_buffer(&wgpu::BufferDescriptor { label: Some("stage"), size: 16, usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false });
            let entries = [
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 2, resource: alpha.as_entire_binding() },
            ];
            let copy = device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("stage"), layout: &self.copy_layout, entries: &entries });
            self.pictures.insert(window, Picture { size, view, copy, alpha, drawn: None, baked: None, idle: 0 });
        }
        self.pictures.get_mut(&window).unwrap()
    }

    fn group(&self, device: &wgpu::Device, baked: Option<&[wgpu::TextureView; 2]>, picture: &wgpu::TextureView) -> wgpu::BindGroup {
        let strip = self.strip.create_view(&Default::default());
        let view = |binding, v| wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(v) };
        let [a, b] = baked.map_or([&self.nothing; 2], |[a, b]| [a, b]);
        let entries = [
            wgpu::BindGroupEntry { binding: 0, resource: self.frame.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            view(2, &strip),
            view(3, a),
            view(4, b),
            view(5, picture),
        ];
        device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("stage"), layout: &self.layout, entries: &entries })
    }

    /// Draws the picture of a window, unless it is the one that is there already.
    fn draw(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, window: (ViewportId, bool), format: wgpu::TextureFormat, shot: &Shot) -> Option<wgpu::CommandBuffer> {
        let Scene::Wgsl(s) = &shot.world.spec().scene else { return None };
        let key = shot.world.spec().key;
        self.scene(device, queue, key, s)?;
        let scale = shot.frame.scale * s.scale;
        let limit = device.limits().max_texture_dimension_2d;
        let size = shot.frame.size.map(|v| ((v * scale).round() as u32).clamp(1, limit));
        let bytes = Frame { scale, ..shot.frame.clone() }.bytes();
        let p = self.picture(device, window, size);
        p.idle = 0;
        queue.write_buffer(&p.alpha, 0, &[shot.alpha, format.is_srgb() as u8 as f32, 0.0, 0.0].map(f32::to_le_bytes).concat());
        if p.drawn.as_ref().is_some_and(|d| d.scene == key && Arc::ptr_eq(&d.strip, &shot.strip) && d.frame == bytes) {
            return None;
        }
        queue.write_buffer(&self.frame, 0, &bytes);
        write(queue, &self.strip, [STRIP as u32, 2], &shot.strip.pixels);
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = |to: &[&wgpu::TextureView], with: &wgpu::RenderPipeline, group: &wgpu::BindGroup| {
            let ops = wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store };
            let all: Vec<_> = to.iter().map(|view| Some(wgpu::RenderPassColorAttachment { view, resolve_target: None, ops, depth_slice: None })).collect();
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor { label: Some("stage"), color_attachments: &all, ..Default::default() });
            pass.set_pipeline(with);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        };
        let scene = self.scenes[key].as_ref()?;
        let baked = match (&scene.bake, s.bake) {
            (Some(bake), Some(how)) => {
                let old = if how == Bake::Window { self.pictures[&window].baked.as_ref().filter(|b| b.0 == key).map(|b| b.1.clone()) } else { scene.baked.clone() };
                Some(old.unwrap_or_else(|| {
                    let size = if let Bake::Fixed(n) = how { [n, n] } else { size };
                    let to = [target(device, size), target(device, size)];
                    pass(&[&to[0], &to[1]], bake, &self.group(device, None, &scene.picture));
                    to
                }))
            }
            _ => None,
        };
        pass(&[&self.pictures[&window].view], &scene.paint, &self.group(device, baked.as_ref(), &scene.picture));
        let p = self.pictures.get_mut(&window)?;
        p.drawn = Some(Drawn { scene: key, frame: bytes, strip: shot.strip.clone() });
        match s.bake {
            Some(Bake::Window) => p.baked = baked.map(|b| (key, b)),
            Some(Bake::Fixed(_)) => self.scenes.get_mut(key)?.as_mut()?.baked = baked,
            None => {}
        }
        Some(encoder.finish())
    }
}

/// What has gone wrong since `errors` began. On a desktop the answer is there at once.
pub fn wrong(errors: wgpu::ErrorScopeGuard) -> Option<wgpu::Error> {
    let answer = std::pin::pin!(errors.pop());
    match answer.poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(e) => e,
        std::task::Poll::Pending => None,
    }
}

impl CallbackTrait for Paint {
    fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, _: &ScreenDescriptor, _: &mut wgpu::CommandEncoder, kept: &mut CallbackResources) -> Vec<wgpu::CommandBuffer> {
        let shot = self.shot.lock().unwrap();
        // Without a card yet and nothing to draw there is no reason to make one, which takes a moment.
        if shot.is_none() && !kept.contains::<Card>() {
            return vec![];
        }
        // Once the graphics card has gone away, what is made is bad. That costs the background and no more.
        let errors = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let card = kept.entry::<Card>().or_insert_with(|| Card::new(device, queue, self.format));
        // Pictures of windows and cards that are gone.
        card.pictures.retain(|_, p| {
            p.idle += 1;
            p.idle < 600
        });
        let Some(shot) = &*shot else { return vec![] };
        // One buffer holds the frame of whatever is drawn next, so each picture is sent off by itself.
        let done = card.draw(device, queue, self.window, self.format, shot);
        if wrong(errors).is_some() {
            card.pictures.remove(&self.window);
        } else if let Some(done) = done {
            queue.submit([done]);
        }
        vec![]
    }

    fn paint(&self, _: egui::PaintCallbackInfo, pass: &mut wgpu::RenderPass<'static>, kept: &CallbackResources) {
        if self.shot.lock().unwrap().is_none() {
            return;
        }
        if let Some(card) = kept.get::<Card>()
            && let Some(p) = card.pictures.get(&self.window).filter(|p| p.drawn.is_some())
        {
            pass.set_pipeline(&card.copy);
            pass.set_bind_group(0, &p.copy, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
