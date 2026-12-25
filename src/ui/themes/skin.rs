//! A theme as it runs: a preset with what the user changed about it. Own themes are kept as JSON in the
//! settings, and every field of them is read by itself, so that a damaged one costs nothing but itself.
use super::{
    super::{settings::Settings, theme::*},
    ALL, End, World, corners::Corners, faces::Faces, find as preset,
};
use eframe::egui::Color32;
use serde_json::{Map, Value};
use std::sync::LazyLock;

pub struct Skin {
    pub world: &'static dyn World,
    /// As shown to the user.
    pub name: String,
    pub roles: [Color32; ROLES],
    pub faces: &'static Faces,
    pub corners: Corners,
    /// Whose background is behind it.
    pub scene: Option<&'static dyn World>,
    /// How strong that is, and how much moves. Both 0 to 1.
    pub strength: f32,
    pub motion: f32,
}

/// What the user changed about a preset. Only that is written down.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Own {
    /// Empty for the one that was not given a name yet.
    pub name: String,
    pub base: String,
    pub accent: Option<Color32>,
    pub second: Option<Color32>,
    /// The key of the theme it comes from, or `NONE`.
    pub background: Option<String>,
    pub strength: Option<f32>,
    pub motion: Option<f32>,
    pub face: Option<String>,
    pub corners: Option<Corners>,
}

pub const NONE: &str = "none";
/// More than anyone would keep, and few enough to read at every change.
const MOST: usize = 64;
const LONGEST: usize = 40;

pub fn hex(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}
pub fn parse_hex(s: &str) -> Option<Color32> {
    let d = s.trim().strip_prefix('#')?;
    (d.len() == 6 && d.bytes().all(|b| b.is_ascii_hexdigit())).then(|| rgb(u32::from_str_radix(d, 16).unwrap()))
}

impl Own {
    fn new(base: &str) -> Self {
        Self { base: base.into(), ..Default::default() }
    }

    fn read(v: &Value) -> Option<Self> {
        let v = v.as_object()?;
        let text = |k: &str| v.get(k).and_then(Value::as_str);
        let share = |k: &str| v.get(k).and_then(Value::as_f64).filter(|n| n.is_finite()).map(|n| n.clamp(0.0, 1.0) as f32);
        let known = |k: &str| text(k).filter(|k| preset(k).is_some()).map(String::from);
        Some(Self {
            name: text("name").unwrap_or_default().trim().chars().filter(|c| !c.is_control()).take(LONGEST).collect(),
            base: known("base").unwrap_or_else(|| "hexed".into()),
            accent: text("accent").and_then(parse_hex),
            second: text("second").and_then(parse_hex),
            background: known("background").or_else(|| text("background").filter(|b| *b == NONE).map(String::from)),
            strength: share("strength"),
            motion: share("motion"),
            face: known("type"),
            corners: text("corners").and_then(|c| Corners::ALL.into_iter().find(|(n, _)| *n == c)).map(|c| c.1),
        })
    }

    fn write(&self) -> Value {
        let mut m = Map::new();
        let mut put = |k: &str, v: Option<Value>| v.map(|v| m.insert(k.into(), v));
        put("name", Some(self.name.clone().into()));
        put("base", Some(self.base.clone().into()));
        put("accent", self.accent.map(|c| hex(c).into()));
        put("second", self.second.map(|c| hex(c).into()));
        put("background", self.background.clone().map(Value::from));
        put("strength", self.strength.map(Value::from));
        put("motion", self.motion.map(Value::from));
        put("type", self.face.clone().map(Value::from));
        put("corners", self.corners.and_then(|c| Corners::ALL.into_iter().find(|a| a.1 == c)).map(|c| c.0.into()));
        Value::Object(m)
    }

    pub fn shown(&self) -> String {
        if self.name.is_empty() { format!("{}, changed", preset(&self.base).unwrap_or(ALL[0]).spec().name) } else { self.name.clone() }
    }

    fn skin(&self) -> Skin {
        let world = preset(&self.base).unwrap_or(ALL[0]);
        let s = world.spec();
        let of = |k: &String| preset(k);
        Skin {
            world,
            name: self.shown(),
            roles: accented(world, self.accent, self.second),
            faces: &self.face.as_ref().and_then(of).unwrap_or(world).spec().faces,
            corners: self.corners.unwrap_or(s.corners),
            scene: self.background.as_ref().map_or(Some(world), of),
            strength: self.strength.unwrap_or(1.0),
            motion: self.motion.unwrap_or(1.0),
        }
    }
}

fn is_taken(name: &str) -> bool {
    ALL.iter().any(|w| w.spec().name.eq_ignore_ascii_case(name) || w.spec().key.eq_ignore_ascii_case(name))
}

/// `name`, or with a number behind it if there is one already.
fn free(name: &str, all: &[Own]) -> String {
    let taken = |n: &str| is_taken(n) || all.iter().any(|o| o.name.eq_ignore_ascii_case(n));
    if !taken(name) { name.into() } else { (2..).map(|i| format!("{name} {i}")).find(|n| !taken(n)).unwrap() }
}

pub fn read(json: &str) -> Vec<Own> {
    let mut out: Vec<Own> = vec![];
    let Ok(Value::Array(all)) = serde_json::from_str(json) else { return out };
    for mut o in all.iter().filter_map(Own::read) {
        if o.name.is_empty() && out.iter().any(|o| o.name.is_empty()) {
            continue;
        }
        if !o.name.is_empty() {
            o.name = free(&o.name, &out);
        }
        out.push(o);
        if out.len() == MOST {
            break;
        }
    }
    out
}

fn written(all: &[Own]) -> String {
    if all.is_empty() { String::new() } else { Value::Array(all.iter().map(Own::write).collect()).to_string() }
}

fn plain(world: &'static dyn World) -> Skin {
    let s = world.spec();
    Skin { world, name: s.name.into(), roles: s.roles, faces: &s.faces, corners: s.corners, scene: Some(world), strength: 1.0, motion: 1.0 }
}

/// What everything starts with.
pub fn first() -> &'static Skin {
    static FIRST: LazyLock<Skin> = LazyLock::new(|| plain(ALL[0]));
    &FIRST
}

/// The theme that `name` stands for: the key of a preset, or the name of an own one.
pub fn find(name: &str, themes: &str) -> Skin {
    if let Some(w) = preset(name) {
        return plain(w);
    }
    read(themes).iter().find(|o| o.name == name).map_or_else(|| plain(ALL[0]), Own::skin)
}

/// Everything there is to choose from, presets first: how the settings call it, and its name.
pub fn names(themes: &str) -> Vec<(String, String)> {
    let presets = ALL.iter().map(|w| (w.spec().key.into(), w.spec().name.into()));
    presets.chain(read(themes).iter().map(|o| (o.name.clone(), o.shown()))).collect()
}

/// The running theme as something that can be changed.
pub fn running(s: &Settings) -> Own {
    match preset(&s.theme) {
        Some(w) => Own::new(w.spec().key),
        None => read(&s.themes).into_iter().find(|o| o.name == s.theme).unwrap_or_else(|| Own::new(ALL[0].spec().key)),
    }
}

/// Changes the running theme. A preset stays what it is: a nameless copy of it takes its place.
pub fn change(s: &mut Settings, to: Own) {
    let mut all = read(&s.themes);
    if to == Own::new(&to.base) {
        all.retain(|o| !o.name.is_empty());
        (s.theme, s.themes) = (to.base, written(&all));
        return;
    }
    if let Some(o) = all.iter_mut().find(|o| o.name == to.name) {
        *o = to.clone();
    } else {
        all.truncate(MOST - 1);
        all.push(to.clone());
    }
    (s.theme, s.themes) = (to.name, written(&all));
}

/// Gives the running theme a name of its own.
pub fn save_as(s: &mut Settings, name: &str) {
    let name: String = name.trim().chars().filter(|c| !c.is_control()).take(LONGEST).collect();
    if name.is_empty() {
        return;
    }
    let mut o = running(s);
    let mut all = read(&s.themes);
    all.retain(|o| !o.name.is_empty());
    all.truncate(MOST - 1);
    o.name = free(&name, &all);
    s.theme = o.name.clone();
    all.push(o);
    s.themes = written(&all);
}

/// Drops the running theme and goes back to the preset it was made of.
pub fn back(s: &mut Settings) {
    let o = running(s);
    let mut all = read(&s.themes);
    all.retain(|a| a.name != o.name);
    (s.theme, s.themes) = (o.base, written(&all));
}

/// The colours of a preset with other accents: whatever follows them moves along, as far towards the
/// writing as it takes to be read or seen.
fn accented(world: &dyn World, accent: Option<Color32>, second: Option<Color32>) -> [Color32; ROLES] {
    let s = world.spec();
    let mut all = s.roles;
    if accent.is_none() && second.is_none() {
        return all;
    }
    let (text, hover) = (all[Role::TEXT as usize], all[Role::HOVER as usize]);
    let until = |c: Color32, least: f32| (0..=50).map(|i| mix(c, text, i as f32 / 50.0)).find(|c| contrast(*c, hover) >= least).unwrap_or(text);
    let ends = [until(accent.unwrap_or(s.roles[Role::A0 as usize]), 3.0), until(second.or(accent).unwrap_or(s.roles[Role::A1 as usize]), 3.0)];
    (all[Role::A0 as usize], all[Role::A1 as usize]) = (ends[0], ends[1]);
    for &(role, end) in s.follows {
        let c = match end {
            End::First => ends[0],
            End::Middle => mix(ends[0], ends[1], 0.6),
            End::Second => ends[1],
        };
        let old = all[role as usize];
        all[role as usize] = if old.a() < 255 {
            fade(c, old.a() as f32 / 255.0)
        } else if matches!(role, Role::LINK | Role::EDIT | Role::MOVED | Role::FLOW | Role::NAME | Role::NUMBER | Role::YOURS) {
            until(c, 4.5)
        } else {
            c
        };
    }
    // What is written on a plate is black or white, whichever is easier to read there.
    for (on, plate) in [(Role::ON_PRESS, Role::PRESS), (Role::ON_HERE, Role::HERE)] {
        if s.follows.iter().any(|f| f.0 == plate) {
            let ground = if s.solid { all[plate as usize] } else { mix(mix(ends[0], ends[1], 0.5), all[0], if plate == Role::PRESS { 0.3 } else { 0.62 }) };
            let better = |a: Color32, b: Color32| if contrast(a, ground) >= contrast(b, ground) { a } else { b };
            all[on as usize] = better(s.roles[on as usize], better(Color32::WHITE, Color32::BLACK));
            if plate == Role::PRESS {
                all[plate as usize] = legible(ground, all[on as usize]);
            }
        }
    }
    all
}
