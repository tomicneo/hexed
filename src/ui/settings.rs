//! Preferences that survive a restart.
use super::{commands::Hands, doc::Bookmark, theme::ByteColors};
use crate::{dbg::Launch, re::know::Project};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub font_size: f32,
    pub colors: ByteColors,
    /// 0 fits as many as the window allows.
    pub columns: u16,
    pub show_va: bool,
    /// Mark in the bytes where structures begin and end.
    pub structures: bool,
    /// Where those marks have their names.
    pub structure_names: Names,
    /// The line of the source above its instructions in the listing.
    pub source_lines: bool,
    /// The code of a function as boxes that lead into each other.
    pub graph: bool,
    /// The same for the pseudocode.
    pub pseudo_graph: bool,
    /// Values at the ends of the lines of a text.
    pub source_values: bool,
    /// The key of a preset or the name of an own theme, see `skin::find`.
    pub theme: String,
    /// The user's own themes. A string of its own for the same reason as `panes`.
    pub themes: String,
    pub reduce_motion: bool,
    /// The theme shows when a program that is debugged starts, stops, crashes or ends.
    pub debug_motion: bool,
    /// The bar with the most used commands below the title bar.
    pub toolbar: bool,
    /// The mouse pointer is hexed's triangle and not that of Windows.
    pub own_pointer: bool,
    /// The light of Lantern comes out everywhere, not only on the start screen and when something happens.
    pub full_light: bool,
    /// Which program the shortcuts are like.
    pub hands: Hands,
    /// Copy the original next to the file as `.bak` the first time it is saved.
    pub backup: bool,
    /// Where every view is, as `panes::Arrangements` reads it. A string of its own, since one name
    /// this version does not know would lose all settings.
    pub panes: String,
    /// Size of everything, 1 being normal.
    pub interface: f32,
    pub recent: Vec<PathBuf>,
    pub bookmarks: BTreeMap<PathBuf, Vec<Bookmark>>,
    /// Names, types and notes the user gave to each file.
    pub projects: BTreeMap<PathBuf, Project>,
    /// Asked for PDBs, and only when the user says so.
    pub symbol_server: String,
    /// How each program was last started under the debugger.
    pub launches: BTreeMap<PathBuf, Launch>,
    /// Who answers for the assistant and what it may do, as `assistant::Config` reads it. A string of its own
    /// for the same reason as `panes`.
    pub assistant: String,
    /// Extra folders to look for PDBs in.
    pub symbol_folders: Vec<PathBuf>,
    /// Show what is going on as an activity in Discord.
    pub discord: bool,
    /// Including the names of files and programs.
    pub discord_names: bool,
}

/// Where the name of a structure is written in the bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Names {
    /// On lines of their own between the rows, at the very byte.
    #[default]
    Inside,
    /// To the right of the rows, which stay together.
    Beside,
}

/// The symbol server that is asked unless the user names another one.
pub const MICROSOFT: &str = "https://msdl.microsoft.com/download/symbols";

impl Settings {
    pub fn marked(&self) -> Option<Names> {
        self.structures.then_some(self.structure_names)
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            font_size: 13.5,
            colors: ByteColors::Class,
            columns: 16,
            show_va: false,
            structures: false,
            structure_names: Names::Inside,
            source_lines: false,
            graph: false,
            pseudo_graph: false,
            source_values: true,
            theme: super::themes::ALL[0].spec().key.into(),
            themes: String::new(),
            reduce_motion: false,
            debug_motion: true,
            toolbar: true,
            own_pointer: true,
            full_light: false,
            hands: Hands::Hexed,
            backup: true,
            panes: String::new(),
            interface: 1.0,
            recent: vec![],
            bookmarks: BTreeMap::new(),
            projects: BTreeMap::new(),
            symbol_server: MICROSOFT.into(),
            launches: BTreeMap::new(),
            assistant: String::new(),
            symbol_folders: vec![],
            discord: false,
            discord_names: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        dbg::{FirstStop, Place, Then, Trigger},
        re::know::{Loose, LooseKind},
    };
    use std::{collections::HashMap, path::Path};

    #[derive(Default)]
    struct Kept(HashMap<String, String>);
    impl eframe::Storage for Kept {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.into(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    /// Written by the last version without journal, prototypes and the second key set.
    const OLD: &str = include_str!("../../tests/data/settings-old.ron");

    #[test]
    fn settings_of_the_last_version_load() {
        let mut k = Kept::default();
        k.0.insert("hexed".into(), OLD.into());
        let s: Settings = eframe::get_value(&k, "hexed").expect("loads");
        assert_eq!((s.font_size, s.columns, s.hands), (15.0, 32, Hands::Hexed));
        assert_eq!((s.theme.as_str(), s.themes.as_str()), ("horizon", ""));
        let file = Path::new("C:/samples/crackme.exe");
        assert_eq!(s.bookmarks[file][0].end, 5);
        let p = &s.projects[file];
        assert_eq!((p.names[&0x1_4000_1490].as_str(), p.names[&0x1_4000_2000].as_str()), ("check \"licence\"", ""));
        assert_eq!((p.types[&0x400].0.as_str(), p.notes[&0x410].lines().count(), p.source.contains("Header")), ("Header", 2, true));
        assert_eq!(p.pdb.as_deref(), Some(Path::new("C:/samples/crackme.pdb")));
        assert!(p.protos.is_empty() && p.slots.is_empty() && p.kept.is_empty() && p.loose.is_empty() && !p.learn && p.template.is_empty());
        let points: Vec<_> = p.breakpoints.iter().map(|b| (b.place.clone(), b.trigger, b.enabled, b.once)).collect();
        assert_eq!(points, [
            (Place::Module("crackme.exe".into(), 0x1490), Trigger::Execute, true, false),
            (Place::Address(0x40_1000), Trigger::ExecuteHardware, false, true),
            (Place::Module("plugin.dll".into(), 0x20), Trigger::Write(4), true, false),
            (Place::Address(0x2000), Trigger::ReadWrite(8), true, false),
        ]);
        assert_eq!(p.breakpoints[0].condition, "rcx == 5 && [rsp+8] != 0");
        assert!(p.breakpoints.iter().all(|b| b.then == Then::Stop && b.log.is_empty() && b.filter.is_empty()));
        let first: Vec<_> = s.launches.values().map(|l| (l.first_stop, l.hide, l.patches.len())).collect();
        assert_eq!(first, [(FirstStop::Entry, false, 0), (FirstStop::Loader, true, 0), (FirstStop::Never, false, 0)]);
    }

    #[test]
    fn what_is_new_comes_back() {
        let mut p = Project { protos: BTreeMap::from([(5, "int f(char *s)".into())]), kept: vec!["[rcx+8]".into()], learn: true, template: "u32 size;".into(), ..Default::default() };
        p.slots.insert((0x1_4000_1000, -8), ("count".into(), "int".into()));
        p.vars.insert(0x1_4000_1000, vec![(crate::re::decompile::Storage::Register("R9D".into(), 0x1_4000_1010), "count".into(), "int".into())]);
        p.holds.insert((0x1_4000_1000, 3), vec![(0x10..0x40, "Player".into())]);
        p.loose.push(Loose { rva: 7, exact: 9, kind: LooseKind::Note, text: "unpacks".into() });
        p.breakpoints.push(crate::dbg::Breakpoint { trigger: Trigger::Touch { write: true, len: 64 }, then: Then::Log, log: "{rcx}".into(), ..crate::dbg::Breakpoint::at(Place::Export("kernel32.dll".into(), "CreateFileW".into())) });
        let s = Settings { hands: Hands::X64dbg, projects: BTreeMap::from([("a".into(), p.clone())]), ..Default::default() };
        let mut k = Kept::default();
        eframe::set_value(&mut k, "hexed", &s);
        let back: Settings = eframe::get_value(&k, "hexed").expect("loads");
        assert_eq!((&back.projects[Path::new("a")], back.hands), (&p, Hands::X64dbg));
    }
}
