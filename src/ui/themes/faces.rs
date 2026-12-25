//! The type of the themes. Geist and JetBrains Mono are part of the program; other faces are those of
//! Windows, read when a theme first needs them. Where one is missing the next in line takes its place.
use super::ALL;
use eframe::egui::{
    Context, FontData, FontDefinitions, FontFamily, Id,
    epaint::text::{FontTweak, VariationCoords},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy)]
pub struct Face {
    /// Files in the folder of Windows' fonts, the first that is there.
    pub files: &'static [&'static str],
    pub axes: &'static [(&'static [u8; 4], f32)],
    pub scale: f32,
    /// The weight of Geist, or of JetBrains Mono, behind it.
    pub own: Own,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Own {
    Geist(f32),
    Mono(f32),
}

pub const fn geist(weight: f32) -> Face {
    Face { files: &[], axes: &[], scale: 1.0, own: Own::Geist(weight) }
}
pub const fn jetbrains(weight: f32) -> Face {
    Face { files: &[], axes: &[], scale: 1.0, own: Own::Mono(weight) }
}
pub const fn windows(files: &'static [&'static str], axes: &'static [(&'static [u8; 4], f32)], scale: f32, own: Own) -> Face {
    Face { files, axes, scale, own }
}

pub struct Faces {
    /// The key of the theme they come from.
    pub key: &'static str,
    pub ui: Face,
    /// Up to 11.5.
    pub small: Face,
    pub medium: Face,
    pub title: Face,
    pub note: Face,
    pub word: Face,
    /// By `Weight`. All as wide as each other.
    pub mono: [Face; 4],
}

impl Faces {
    fn all(&self) -> [(&'static str, &Face); 10] {
        let [a, b, c, d] = &self.mono;
        [("ui", &self.ui), ("small", &self.small), ("medium", &self.medium), ("title", &self.title), ("note", &self.note), ("word", &self.word), ("thin", a), ("mono", b), ("strong", c), ("heavy", d)]
    }
    fn is_ours(&self) -> bool {
        self.all().iter().all(|f| f.1.files.is_empty())
    }
}

/// The names egui knows them by.
pub struct Families {
    pub ui: FontFamily,
    pub small: FontFamily,
    pub medium: FontFamily,
    pub title: FontFamily,
    pub note: FontFamily,
    pub word: FontFamily,
    pub mono: [FontFamily; 4],
}

fn family(key: &str, name: &str) -> FontFamily {
    match (key, name) {
        // What the first theme writes with is also what egui falls back to.
        ("hexed", "ui" | "small" | "note") => FontFamily::Proportional,
        ("hexed", "medium" | "title" | "word") => FontFamily::Name("medium".into()),
        ("hexed", _) => FontFamily::Monospace,
        _ => FontFamily::Name(format!("{key}/{name}").into()),
    }
}

pub fn families(f: &'static Faces) -> Arc<Families> {
    thread_local! { static MADE: RefCell<HashMap<&'static str, Arc<Families>>> = RefCell::default(); }
    MADE.with_borrow_mut(|made| {
        let new = || {
            let of = |name| family(f.key, name);
            Arc::new(Families { ui: of("ui"), small: of("small"), medium: of("medium"), title: of("title"), note: of("note"), word: of("word"), mono: ["thin", "mono", "strong", "heavy"].map(of) })
        };
        made.entry(f.key).or_insert_with(new).clone()
    })
}

/// Where Windows has its fonts.
pub fn folder() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(|| "C:/Windows".into(), PathBuf::from).join("Fonts")
}

fn ours(own: Own) -> &'static [u8] {
    match own {
        Own::Geist(_) => include_bytes!("../../../assets/fonts/Geist.ttf"),
        Own::Mono(_) => include_bytes!("../../../assets/fonts/JetBrainsMono.ttf"),
    }
}

/// A file of Windows, kept for good once read: egui copies fonts whose bytes are not static.
fn read(folder: &Path, name: &'static str, scale: f32) -> Option<&'static [u8]> {
    static READ: Mutex<Option<HashMap<(PathBuf, u32), Option<&'static [u8]>>>> = Mutex::new(None);
    let key = (folder.join(name), scale.to_bits());
    *READ.lock().unwrap().get_or_insert_default().entry(key).or_insert_with_key(|(path, _)| {
        let mut bytes = std::fs::read(path).ok()?;
        larger(&mut bytes, scale)?;
        airy(&mut bytes)?;
        lining(&mut bytes);
        Some(bytes.leak())
    })
}

fn u16_at(font: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*font.get(at..)?.first_chunk()?))
}

/// Where a table begins.
fn table(font: &[u8], tag: &[u8; 4]) -> Option<usize> {
    let entry = (0..u16_at(font, 4)? as usize).map(|i| 12 + i * 16).find(|&e| font.get(e..e + 4) == Some(tag))?;
    Some(u32::from_be_bytes(*font.get(entry + 8..)?.first_chunk()?) as usize)
}

/// By what the font says of itself: `FontTweak::scale` is not in what egui says of the width of a glyph.
fn larger(font: &mut [u8], scale: f32) -> Option<()> {
    let at = table(font, b"head")? + 18;
    let em = u16_at(font, at)? as f32 / scale;
    font.get_mut(at..at + 2)?.copy_from_slice(&(em.round() as u16).to_be_bytes());
    Some(())
}

/// Rows as far apart as with Geist, 1.3 of the size: Sitka and Consolas say 1.0, on which lines run into
/// each other. The space goes in evenly above and below. `None` if this is no font that can be used.
fn airy(font: &mut [u8]) -> Option<()> {
    let (head, hhea, os2) = (table(font, b"head")?, table(font, b"hhea")?, table(font, b"OS/2")?);
    let em = u16_at(font, head + 18)? as f32;
    let (up, down) = (u16_at(font, hhea + 4)? as i16 as f32, -(u16_at(font, hhea + 6)? as i16 as f32));
    let more = ((1.3 * em - up - down) / 2.0).max(0.0);
    let (up, down) = ((up + more) as i16, (down + more) as i16);
    let mut put = |at: usize, v: i16| font.get_mut(at..at + 2).map(|b| b.copy_from_slice(&v.to_be_bytes()));
    for at in [hhea + 4, os2 + 68] {
        put(at, up)?;
        put(at + 2, -down)?;
        put(at + 4, 0)?;
    }
    put(os2 + 74, up)?;
    put(os2 + 76, down)?;
    Some(())
}

/// Digits as high as capitals where a font also has the old kind, in which 0x10 reads like oxio. That is a
/// feature that nobody can ask egui for, so it gets the name of one that is always on.
fn lining(font: &mut [u8]) -> Option<()> {
    let gsub = table(font, b"GSUB")?;
    let list = gsub + u16_at(font, gsub + 6)? as usize;
    for i in 0..u16_at(font, list)? as usize {
        let tag = font.get_mut(list + 2 + i * 6..)?.first_chunk_mut::<4>()?;
        if tag == b"lnum" {
            *tag = *b"clig";
        }
    }
    Some(())
}

/// All families of all themes. With `folder` those of Windows are read, else what is behind them stands in.
pub fn definitions(folder: Option<&Path>) -> FontDefinitions {
    // The defaults stay behind ours as fallbacks for symbols and emoji.
    let mut f = FontDefinitions::default();
    // Icons stand on the baseline of the first font, which is that of the first theme.
    let first = Own::Geist(400.0);
    f.font_data.insert("geist-400".into(), data(ours(first), &[(b"wght", 400.0)]));
    f.families.entry(FontFamily::Proportional).or_default().insert(0, "geist-400".into());
    egui_phosphor::add_to_fonts(&mut f, egui_phosphor::Variant::Regular);
    let behind = f.families[&FontFamily::Proportional][1..].to_vec();
    let behind_mono = f.families[&FontFamily::Monospace].clone();
    for faces in ALL.map(|w| &w.spec().faces) {
        for (name, face) in faces.all() {
            let (tag, weight) = match face.own {
                Own::Geist(w) => ("geist", w),
                Own::Mono(w) => ("jbm", w),
            };
            let own = format!("{tag}-{weight}");
            f.font_data.entry(own.clone()).or_insert_with(|| data(ours(face.own), &[(b"wght", weight)]));
            let mut line = vec![own];
            if let Some(folder) = folder
                && let Some((file, bytes)) = face.files.iter().find_map(|n| Some((n, read(folder, n, face.scale)?)))
            {
                let id = format!("{file} {:?} {}", face.axes.iter().map(|a| a.1).collect::<Vec<_>>(), face.scale);
                f.font_data.entry(id.clone()).or_insert_with(|| data(bytes, face.axes));
                line.insert(0, id);
            }
            line.extend(if tag == "jbm" { behind_mono.clone() } else { behind.clone() });
            f.families.insert(family(faces.key, name), line);
        }
    }
    f
}

fn data(bytes: &'static [u8], axes: &[(&'static [u8; 4], f32)]) -> Arc<FontData> {
    let tweak = FontTweak { coords: VariationCoords::new(axes.iter().map(|(t, v)| (**t, *v))), ..Default::default() };
    Arc::new(FontData::from_static(bytes).tweak(tweak))
}

fn loaded() -> Id {
    Id::unique("fonts-of-windows")
}

pub fn install(ctx: &Context) {
    ctx.set_fonts(definitions(None));
    ctx.data_mut(|d| d.remove_temp::<bool>(loaded()));
}

/// Sees to it that these can be written with, which may take until the next frame.
pub fn load(ctx: &Context, f: &Faces) {
    if !f.is_ours() && ctx.data(|d| d.get_temp::<bool>(loaded())).is_none() {
        ctx.data_mut(|d| d.insert_temp(loaded(), true));
        ctx.set_fonts(definitions(Some(&folder())));
        ctx.request_repaint();
    }
}

/// The same for all themes, which the picker shows side by side.
pub fn load_all(ctx: &Context) {
    ALL.iter().for_each(|w| load(ctx, &w.spec().faces));
}
