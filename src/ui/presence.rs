//! What Discord is told about the app. The only place that decides what leaves this computer.
use super::{App, dialogs::Dialog, widgets::size};
use crate::{
    dbg::Status,
    presence::{APP_ID, Activity},
    re::image::Arch,
};
use eframe::egui::Context;
use std::path::Path;

/// What is going on, as far as it may be told: names are there only if the user shows them.
#[derive(Clone, PartialEq, Debug)]
pub enum Scene {
    Idle,
    /// `image` is the format and architecture of an executable.
    File { image: Option<(&'static str, Arch)>, size: u64, edited: bool, name: Option<String> },
    Debugging { arch: Arch, now: &'static str, name: Option<String> },
    /// A program that runs and is not debugged.
    Looking { arch: Arch, name: Option<String> },
    Comparing { names: Option<(String, String)> },
}

pub fn describe(scene: &Scene) -> Activity {
    let kind = |a: Arch, what: &str| if a == Arch::Other { format!("an unknown {what}") } else { format!("an {} {what}", a.label()) };
    let (details, state) = match scene {
        Scene::Idle => ("No file open".into(), String::new()),
        Scene::File { image, size: n, edited, name } => {
            let doing = match (image, edited) {
                (Some(_), true) => "Patching",
                (Some(_), false) => "Reversing",
                (None, true) => "Editing",
                (None, false) => "Viewing",
            };
            let what = name.clone().unwrap_or_else(|| image.map_or("a file".into(), |i| kind(i.1, "executable")));
            let format = image.map_or(String::new(), |(f, a)| match name {
                Some(_) if a != Arch::Other => format!("{f} {}, ", a.label()),
                _ => format!("{f}, "),
            });
            (format!("{doing} {what}"), format!("{format}{}", size(*n)))
        }
        Scene::Debugging { arch, now, name } => (format!("Debugging {}", name.clone().unwrap_or_else(|| kind(*arch, "program"))), now.to_string()),
        Scene::Looking { arch, name } => (format!("Looking at {}", name.clone().unwrap_or_else(|| kind(*arch, "program"))), "Running".into()),
        Scene::Comparing { names } => ("Comparing two files".into(), names.as_ref().map_or(String::new(), |(a, b)| format!("{a} and {b}"))),
    };
    Activity { details, state }
}

impl App {
    pub fn scene(&self) -> Scene {
        // Never more than the last part of a path, and only when asked to.
        let name = |p: &Path| p.file_name().filter(|_| self.settings.discord_names).map(|n| n.to_string_lossy().into_owned());
        let of = |i: usize| self.docs[i].buffer.path.as_deref().and_then(name);
        if let Some(v) = self.debug.view().filter(|v| v.alive()) {
            if v.looks {
                return Scene::Looking { arch: v.arch, name: name(&v.program) };
            }
            let now = match v.status {
                Status::Running => "Running",
                Status::Stopped(_) => "Stopped",
                _ => "Starting",
            };
            return Scene::Debugging { arch: v.arch, now, name: name(&v.program) };
        }
        if let Some((l, r)) = self.pair() {
            return Scene::Comparing { names: of(l).zip(of(r)) };
        }
        let Some(d) = self.doc() else { return Scene::Idle };
        Scene::File { image: d.image.as_ref().map(|i| (i.format, i.arch)), size: d.len(), edited: d.buffer.dirty(), name: of(self.active) }
    }

    /// Keep Discord up to date, if it is wanted. Call once per frame.
    pub(super) fn tell_discord(&mut self, ctx: &Context) {
        // The status is only drawn in Preferences, so only then may a change of it cause a frame.
        if self.presence.watch(matches!(self.dialog, Some(Dialog::Preferences))) {
            ctx.request_repaint();
        }
        let want = self.settings.discord.then(|| (APP_ID.to_string(), describe(&self.scene())));
        let ctx = ctx.clone();
        self.presence.update(want, move || ctx.request_repaint());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(s: Scene) -> (String, String) {
        let a = describe(&s);
        (a.details, a.state)
    }
    fn is(s: Scene, details: &str, state: &str) {
        assert_eq!(told(s), (details.into(), state.into()));
    }

    #[test]
    fn without_names() {
        let file = |image, edited| Scene::File { image, size: 1_258_291, edited, name: None };
        is(Scene::Idle, "No file open", "");
        is(file(Some(("PE32+", Arch::X64)), false), "Reversing an x64 executable", "PE32+, 1.2 MB");
        is(file(Some(("ELF32", Arch::Arm)), true), "Patching an ARM executable", "ELF32, 1.2 MB");
        is(file(Some(("ELF64", Arch::Other)), false), "Reversing an unknown executable", "ELF64, 1.2 MB");
        is(file(None, false), "Viewing a file", "1.2 MB");
        is(file(None, true), "Editing a file", "1.2 MB");
        is(Scene::Debugging { arch: Arch::X64, now: "Running", name: None }, "Debugging an x64 program", "Running");
        is(Scene::Debugging { arch: Arch::X86, now: "Stopped", name: None }, "Debugging an x86 program", "Stopped");
        is(Scene::Looking { arch: Arch::X64, name: None }, "Looking at an x64 program", "Running");
        is(Scene::Comparing { names: None }, "Comparing two files", "");
    }

    #[test]
    fn with_names() {
        let name = Some("crackme.exe".to_string());
        is(Scene::File { image: Some(("PE32+", Arch::X64)), size: 4096, edited: false, name: name.clone() }, "Reversing crackme.exe", "PE32+ x64, 4.0 KB");
        is(Scene::File { image: None, size: 10, edited: true, name: Some("notes.bin".into()) }, "Editing notes.bin", "10 B");
        is(Scene::Debugging { arch: Arch::X64, now: "Stopped", name }, "Debugging crackme.exe", "Stopped");
        is(Scene::Comparing { names: Some(("a.exe".into(), "b.exe".into())) }, "Comparing two files", "a.exe and b.exe");
    }
}
