//! The colours and type of the running theme, and the egui style made of them. The code asks for a role
//! such as `TEXT()`, never for a colour. `dress` sets them once a frame.
use super::{
    anim,
    settings::Settings,
    themes::{
        Weight, World, corners::Corners,
        faces::{self, Families},
        skin::{self, Skin},
    },
};
use eframe::egui::{self, Color32, Context, CornerRadius, FontFamily, FontId, Id, Stroke, TextStyle, Vec2, epaint::Shadow};
use serde::{Deserialize, Serialize};
use std::{
    cell::{Cell, RefCell},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

macro_rules! roles {
    ($($(#[$doc:meta])* $name:ident)*) => {
        #[allow(clippy::upper_case_acronyms, non_camel_case_types, reason = "named like the functions")]
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum Role { $($(#[$doc])* $name),* }
        impl Role {
            pub const ALL: [Role; [$(Role::$name),*].len()] = [$(Role::$name),*];
        }
        $($(#[$doc])* #[allow(non_snake_case, reason = "a colour reads like a constant")] pub fn $name() -> Color32 { role(Role::$name) })*
    };
}

roles! {
    BG
    /// Popups float above the ground, so they get the faintest lift.
    RAISED
    HOVER LINE LINE_STRONG TEXT DIM FAINT
    /// What is brightened goes towards this.
    LOUD
    /// The ends of the accent.
    A0 A1
    PRESS ON_PRESS
    LINK WARN ON_WARN ERROR ON_ERROR
    /// Where one is: caret, open tab, current row.
    HERE ON_HERE
    /// Changed by the user, changed by the program, breakpoints, the next instruction, named by the user.
    EDIT MOVED STOP NEXT YOURS
    CLOSE
    /// As bright as a background may get behind text; as dark on paper.
    LIMIT
    // Washes, which lie behind text.
    SELECT DIFF HIT FOUND MARK NEAR NEXT_ROW
    // Words of code.
    FLOW REGISTER NUMBER NAME QUOTE COMMENT SIGN
    /// Leading zeroes of an address.
    LEAD
    // Bytes, by what they are and by their value.
    ZERO CONTROL ASCII HIGH FF PLAIN LOW MID TOP
    // The map of the file, and of the memory of a program.
    MAP_ZERO MAP_LOW MAP_TEXT MAP_HIGH MEM_EXEC MEM_WRITE MEM_BOTH MEM_READ
    /// Over everything behind a dialog.
    SCRIM
    SHADOW
    /// Round the caret and the main button. Transparent where a theme has none.
    BLOOM
}
pub const ROLES: usize = Role::ALL.len();

impl Role {
    /// Grounds and washes. When a dark theme becomes a light one these mix, and the rest changes at once.
    pub fn is_ground(self) -> bool {
        use Role::*;
        matches!(self, BG | RAISED | HOVER | LINE | LINE_STRONG | LIMIT | SELECT | DIFF | HIT | FOUND | MARK | NEAR | NEXT_ROW | LEAD | SCRIM | SHADOW | BLOOM) || self as usize >= MAP_ZERO as usize
    }
}

pub const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
/// `fade`, for a table of colours.
pub const fn wash(hex: u32, a: f32) -> Color32 {
    const fn part(v: u32, a: f32) -> u8 {
        ((v & 255) as f32 * a + 0.5) as u8
    }
    Color32::from_rgba_premultiplied(part(hex >> 16, a), part(hex >> 8, a), part(hex, a), part(255, a))
}
/// The colours of a theme by their names. Does not compile if one is missing.
pub const fn palette(list: &[(Role, Color32)]) -> [Color32; ROLES] {
    let (mut all, mut set) = ([Color32::BLACK; ROLES], [false; ROLES]);
    let mut i = 0;
    while i < list.len() {
        all[list[i].0 as usize] = list[i].1;
        set[list[i].0 as usize] = true;
        i += 1;
    }
    i = 0;
    while i < ROLES {
        assert!(set[i], "a role has no colour");
        i += 1;
    }
    all
}

/// What the painters go by right now, besides the colours.
#[derive(Clone)]
struct Now {
    world: &'static dyn World,
    families: Arc<Families>,
    corners: Corners,
    /// Whose background it is.
    scene: Option<&'static dyn World>,
    /// Differs whenever a colour or a face does.
    version: u64,
}

thread_local! {
    // Windows that were pulled out are drawn on the same thread, and tests run on several.
    static LIVE: [Cell<Color32>; ROLES] = skin::first().roles.map(Cell::new);
    static NOW: RefCell<Now> = RefCell::new(now(skin::first(), 0));
}

fn now(s: &Skin, version: u64) -> Now {
    Now { world: s.world, families: faces::families(s.faces), corners: s.corners, scene: s.scene, version }
}

pub fn role(r: Role) -> Color32 {
    LIVE.with(|l| l[r as usize].get())
}
/// The theme whose painters are at work.
pub fn world() -> &'static dyn World {
    NOW.with_borrow(|n| n.world)
}
pub fn corners() -> Corners {
    NOW.with_borrow(|n| n.corners)
}
/// The theme whose background is shown, which the user may have chosen by itself.
pub fn background() -> Option<&'static str> {
    NOW.with_borrow(|n| n.scene.map(|w| w.spec().key))
}
/// Changes with every colour, for what is kept from frame to frame.
pub fn version() -> u64 {
    NOW.with_borrow(|n| n.version)
}

/// Dark writing on light ground?
pub fn is_light(roles: &[Color32; ROLES]) -> bool {
    luminance(roles[Role::BG as usize]) > luminance(roles[Role::TEXT as usize])
}

fn write(roles: &[Color32; ROLES], n: Now) {
    LIVE.with(|l| l.iter().zip(roles).for_each(|(l, c)| l.set(*c)));
    NOW.set(n);
}

/// How the theme changes, kept with the window.
#[derive(Clone)]
struct Change {
    /// What the settings said, or what is being tried.
    asked: (String, String),
    from: Arc<Skin>,
    to: Arc<Skin>,
    /// The colours when it began, which may have been a mixture themselves.
    start: [Color32; ROLES],
    colors: [Color32; ROLES],
    began: f64,
    /// 0 to 1.
    done: f32,
    now: Now,
}

/// Seconds from one theme to another.
const CHANGE: f64 = 0.35;

fn fresh() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(1);
    LAST.fetch_add(1, Ordering::Relaxed)
}

fn key() -> Id {
    Id::unique("theme-change")
}

/// First thing in a frame: the theme of the settings, or the one that is being tried, or what is between
/// the last one and that.
pub fn dress(ctx: &Context, settings: &Settings) {
    let tried = ctx.data_mut(|d| d.remove_temp::<String>(Id::unique("theme-tried")));
    let theme = tried.as_deref().unwrap_or(&settings.theme);
    let old = ctx.data(|d| d.get_temp::<Arc<Change>>(key()));
    let calm = |s: &Skin| anim::set_amount(if settings.reduce_motion { 0.0 } else { s.motion });
    let mut c = match old {
        // At rest there is nothing to work out, only to put in place: another window may have been drawn.
        Some(c) if c.asked.0 == theme && c.asked.1 == settings.themes => {
            calm(&c.to);
            if c.done == 1.0 {
                return write(&c.colors, c.now.clone());
            }
            (*c).clone()
        }
        old => {
            let to = Arc::new(skin::find(theme, &settings.themes));
            calm(&to);
            faces::load(ctx, to.faces);
            let first = old.is_none();
            let (from, start) = old.map_or_else(|| (to.clone(), to.roles), |c| (if c.done < 0.5 { c.from.clone() } else { c.to.clone() }, c.colors));
            let now = now(&from, fresh());
            Change { asked: (theme.into(), settings.themes.clone()), from, to, start, colors: start, began: ctx.input(|i| i.time), done: if first { 1.0 } else { 0.0 }, now }
        }
    };
    if c.done < 1.0 && !anim::reduced() {
        c.done = ((ctx.input(|i| i.time) - c.began) / CHANGE).clamp(0.0, 1.0) as f32;
    } else {
        c.done = 1.0;
    }
    // Also after the last step, since egui takes up a style with the next frame.
    ctx.request_repaint();
    c.colors = between(&c.start, &c.to.roles, c.done * c.done * (3.0 - 2.0 * c.done));
    c.now = now(if c.done < 0.5 { &c.from } else { &c.to }, fresh());
    write(&c.colors, c.now.clone());
    style(ctx);
    ctx.data_mut(|d| d.insert_temp(key(), Arc::new(c)));
}

/// Tries a theme for this frame without setting it. Whoever wants it to stay says so in every frame, so
/// that nothing is left of it, however it ends.
pub fn try_on(ctx: &Context, name: &str) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("theme-tried"), name.to_owned()));
    if ctx.data(|d| d.get_temp::<Arc<Change>>(key())).is_none_or(|c| c.asked.0 != name) {
        ctx.request_repaint();
    }
}

/// What the window goes for, and how far it is: old and new skin, and 0 to 1.
pub fn change(ctx: &Context) -> Option<(Arc<Skin>, Arc<Skin>, f32)> {
    ctx.data(|d| d.get_temp::<Arc<Change>>(key())).map(|c| (c.from.clone(), c.to.clone(), c.done))
}

/// Mixes grounds. Between light and dark the rest jumps once the new writing is the easier one to read.
fn between(a: &[Color32; ROLES], b: &[Color32; ROLES], t: f32) -> [Color32; ROLES] {
    let ground = mix(a[0], b[0], t);
    let text = |of: &[Color32; ROLES]| contrast(of[Role::TEXT as usize], ground);
    let jumps = is_light(a) != is_light(b);
    let late = t >= 1.0 || text(b) > text(a);
    std::array::from_fn(|i| if !jumps || Role::ALL[i].is_ground() { mix(a[i], b[i], t) } else if late { b[i] } else { a[i] })
}

/// Another theme for as long as `draw` runs, such as in a card that shows it.
pub fn with<T>(s: &Skin, draw: impl FnOnce() -> T) -> T {
    /// Puts back what was there, whatever happens in between.
    struct Back([Color32; ROLES], Option<Now>);
    impl Drop for Back {
        fn drop(&mut self) {
            write(&self.0, self.1.take().unwrap());
        }
    }
    let _back = Back(Role::ALL.map(role), Some(NOW.with_borrow(Now::clone)));
    write(&s.roles, now(s, fresh()));
    draw()
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}
/// Along the accent, from one end at 0 to the other at 1.
pub fn accent(t: f32) -> Color32 {
    mix(A0(), A1(), t)
}
pub fn fade(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}

/// 0 for black, 1 for white, as the eye adds it up.
pub(super) fn luminance(c: Color32) -> f32 {
    let part = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b())
}
/// 1 for the same brightness, 21 for black on white.
pub fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
/// `ground`, moved away from `on` until that can be read on it.
pub fn legible(ground: Color32, on: Color32) -> Color32 {
    let away = if luminance(on) > 0.18 { Color32::BLACK } else { Color32::WHITE };
    (0..=20).map(|i| mix(ground, away, i as f32 / 20.0)).find(|c| contrast(*c, on) >= 4.5).unwrap_or(away)
}

/// The colour of a value that the program changed `age` stops ago, unless it is like any other by now.
pub fn moved(age: u32) -> Option<Color32> {
    (world().spec().moved)(age)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum ByteColors {
    #[default]
    Class,
    Value,
    Plain,
}

impl ByteColors {
    pub const ALL: [ByteColors; 3] = [ByteColors::Class, ByteColors::Value, ByteColors::Plain];
    pub fn label(self) -> &'static str {
        ["By type", "By value", "Plain"][self as usize]
    }
}

pub fn byte_color(b: u8, mode: ByteColors) -> Color32 {
    match mode {
        _ if b == 0 => ZERO(),
        ByteColors::Plain => PLAIN(),
        ByteColors::Value => mix(mix(LOW(), MID(), b as f32 / 150.0), TOP(), (b as f32 - 120.0) / 135.0),
        ByteColors::Class => match b {
            0x20..=0x7E => ASCII(),
            0xFF => FF(),
            0x80.. => HIGH(),
            _ => CONTROL(),
        },
    }
}

fn face(size: f32, of: impl Fn(&Families) -> &FontFamily) -> FontId {
    FontId::new(size, NOW.with_borrow(|n| of(&n.families).clone()))
}
pub fn ui(size: f32) -> FontId {
    face(size, |f| if size <= 11.5 { &f.small } else { &f.ui })
}
pub fn medium(size: f32) -> FontId {
    face(size, |f| &f.medium)
}
pub fn title(size: f32) -> FontId {
    face(size, |f| &f.title)
}
/// What is said beside the matter itself: comments, notes, explanations.
pub fn aside(size: f32) -> FontId {
    face(size, |f| &f.note)
}
/// The name of the program on the start screen.
pub fn word(size: f32) -> FontId {
    face(size, |f| &f.word)
}
pub fn mono(size: f32) -> FontId {
    mono_in(Weight::Normal, size)
}
pub fn mono_in(w: Weight, size: f32) -> FontId {
    face(size, |f| &f.mono[w as usize])
}
pub fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("phosphor".into()))
}

/// What is the same in every theme, and the first of them. `dress` takes it from there.
pub fn install(ctx: &Context) {
    faces::install(ctx);
    ctx.add_plugin(super::themes::corners::Cutter);
    super::cut::install(ctx);
    super::pointer::install(ctx);
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    let s = skin::first();
    write(&s.roles, now(s, fresh()));
    style(ctx);
}

/// The running theme as egui wants it.
fn style(ctx: &Context) {
    let light = is_light(&Role::ALL.map(role));
    let bars = world().spec().bars;
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.text_styles = [
            (TextStyle::Small, ui(11.0)),
            (TextStyle::Body, ui(13.0)),
            (TextStyle::Button, ui(13.0)),
            (TextStyle::Heading, medium(16.0)),
            (TextStyle::Monospace, mono(12.5)),
        ]
        .into();
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(10.0, 5.0);
        s.spacing.menu_margin = 6.into();
        s.spacing.interact_size.y = 24.0;
        s.spacing.scroll.floating = true;
        s.spacing.scroll.bar_width = bars[1];
        s.spacing.scroll.floating_width = bars[0];
        s.interaction.selectable_labels = false;
        s.interaction.tooltip_delay = 0.35;

        let v = &mut s.visuals;
        v.dark_mode = !light;
        v.panel_fill = BG();
        v.window_fill = RAISED();
        v.extreme_bg_color = BG();
        v.faint_bg_color = HOVER();
        v.window_stroke = Stroke::new(1.0, LINE_STRONG());
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(10);
        v.popup_shadow = Shadow { offset: [0, 8], blur: 28, spread: 0, color: SHADOW() };
        v.window_shadow = v.popup_shadow;
        v.hyperlink_color = LINK();
        v.selection.bg_fill = SELECT();
        v.selection.stroke = Stroke::new(1.0, TEXT());
        v.text_cursor.stroke = Stroke::new(1.5, HERE());
        v.weak_text_color = Some(FAINT());
        for (w, fill, fg) in [
            (&mut v.widgets.noninteractive, Color32::TRANSPARENT, TEXT()),
            (&mut v.widgets.inactive, Color32::TRANSPARENT, DIM()),
            (&mut v.widgets.hovered, HOVER(), TEXT()),
            (&mut v.widgets.active, LINE_STRONG(), TEXT()),
            (&mut v.widgets.open, HOVER(), TEXT()),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1.0, fg);
            w.corner_radius = CornerRadius::same(6);
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE());
    });
}
