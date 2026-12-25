//! Reads the files of ReClass.NET and of the older tools it comes from.
use crate::re::know::Object;

pub struct Imported {
    /// C declarations.
    pub source: String,
    pub objects: Vec<Object>,
    /// Whether they are for 64-bit programs, if the file says.
    pub wide: Option<bool>,
    pub left_out: Vec<String>,
}

/// `taken` tells which names are used already.
pub fn read(_bytes: &[u8], _ptr: u8, _taken: &dyn Fn(&str) -> bool) -> Result<Imported, String> {
    Err("Not there yet".into())
}
