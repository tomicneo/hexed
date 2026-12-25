//! Texts that somebody wrote, tied to bytes, instructions and variables.
//!
//! A header says what a structure is, a source file what instructions are. `Lines` ties a PDB's lines
//! and variables to addresses, `find` looks for its files on this computer.
pub mod amend;
mod declare;
mod definition;
mod find;
mod frame;
pub mod ground;
mod headers;
pub mod holds;
mod kept;
mod lines;
mod module;
mod names;
pub mod say;
mod text;
mod vars;

pub use definition::{Definition, Member, definition, meant};
pub use find::{Place, Roots, find, text};
pub use headers::{Headers, Why};
pub use kept::{Again, Kept};
pub use lines::{At, Code, FileId, Level, Lines, Start};
pub use text::{From, Ink, Language, Span, Text};
pub use vars::{Part, Variable, Where};

/// What a compiler noted down about the contents of a file.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Checksum {
    None,
    Md5([u8; 16]),
    Sha1([u8; 20]),
    Sha256([u8; 32]),
}

impl Checksum {
    fn new(kind: u8, bytes: &[u8]) -> Self {
        let made = match kind {
            1 => bytes.try_into().map(Self::Md5),
            2 => bytes.try_into().map(Self::Sha1),
            3 => bytes.try_into().map(Self::Sha256),
            _ => return Self::None,
        };
        made.unwrap_or(Self::None)
    }
}

/// A source file as a PDB names it.
#[derive(Clone, PartialEq, Debug)]
pub struct SourceFile {
    pub path: String,
    /// Each as some part of the program has it: parts that a build did not need to make again keep the
    /// old one. Empty if none is known.
    pub checksums: Vec<Checksum>,
}
