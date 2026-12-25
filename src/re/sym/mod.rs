//! Names: from debug information, and worked out from the code itself.
use super::{
    image::{Arch, Image, Symbol},
    types::{Mark, TypeLib},
};
use crate::core::{buffer::Snapshot, jobs::Token};
use std::{path::PathBuf, sync::Arc};

pub mod debug;
pub mod derive;

/// Where a name came from. Later variants win when several name one address.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum Source {
    /// Worked out by hexed: thunks, RTTI, runtime tables, API hashes.
    Derived,
    /// Seen while the program ran, such as where a pointer leads.
    Seen,
    /// Imports, exports and symbol tables in the file.
    #[default]
    File,
    /// A PDB or other debug information.
    Debug,
    /// Typed in by the user.
    User,
}

impl Source {
    pub const ALL: [Source; 5] = [Source::Derived, Source::Seen, Source::File, Source::Debug, Source::User];
    pub fn label(self) -> &'static str {
        ["Worked out", "Seen running", "In the file", "Debug info", "Yours"][self as usize]
    }
}

/// Which PDB a PE file was built with, from its CodeView record.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PdbId {
    /// File name only, such as `kernel32.pdb`.
    pub name: String,
    /// The path recorded by the linker, which may be a full one.
    pub path: String,
    /// GUID digits then age, as symbol servers spell it.
    pub key: String,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub enum DebugState {
    /// The file names no debug information.
    #[default]
    None,
    /// It names a PDB that is not on this computer.
    Missing(PdbId),
    Loaded { id: Option<PdbId>, from: PathBuf, names: usize, types: usize },
    /// Found, but unusable. The text says why in plain words.
    Failed { id: Option<PdbId>, why: String },
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// A file the user picked. Used even if its GUID does not match, with the mismatch reported.
    pub chosen: Option<PathBuf>,
    /// Folders to look in besides the file's own folder and the path the linker recorded.
    pub folders: Vec<PathBuf>,
    /// Where downloads go, laid out like a symbol store: `name.pdb/KEY/name.pdb`.
    pub cache: Option<PathBuf>,
    /// Folders with sources that the user has named. The PDB can lie anywhere in them or in the project
    /// around the file.
    pub grounds: Vec<PathBuf>,
}

#[derive(Clone, Default)]
pub struct Loaded {
    pub symbols: Vec<Symbol>,
    pub types: Option<Arc<TypeLib>>,
    /// Typed globals the debug information describes.
    pub marks: Vec<Mark>,
    pub state: DebugState,
}

/// What analysis of the code found.
#[derive(Clone, Default)]
pub struct Found {
    pub symbols: Vec<Symbol>,
    pub marks: Vec<Mark>,
    /// File offset of an instruction or constant, and a short remark for it.
    pub notes: Vec<(u64, String)>,
}

/// Input of `derive::find`. `image` already carries names from debug information.
pub struct Code<'a> {
    pub snap: &'a Snapshot,
    pub image: Option<&'a Arc<Image>>,
    pub arch: Arch,
    pub token: &'a Token,
}
