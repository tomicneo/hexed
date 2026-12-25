//! Classes written out for other programs, with checks that the compiler there lays them out the same.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    C,
    Cpp,
    Rust,
    CSharp,
}

pub struct Emitted {
    pub text: String,
    /// What could not be said in this language, and why.
    pub left_out: Vec<String>,
}

/// `notes` gives the comment on a field, by class and offset.
pub fn emit(_types: &Types, _roots: &[&str], _lang: Lang, _notes: &dyn Fn(&str, u32) -> Option<String>) -> Emitted {
    Emitted { text: String::new(), left_out: vec![] }
}
