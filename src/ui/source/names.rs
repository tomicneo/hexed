//! What a word of the program means at one place in it. The window reads a value there at once and the
//! engine is told where it lies, but both have to mean the same.
use crate::{
    re::{
        source::{
            Lines, Part, Variable, Where,
            say::{Known, Say},
        },
        types::{Mark, Origin, Types},
    },
    ui::doc::Doc,
};

/// One place in the program.
pub(super) struct Words<'a> {
    pub doc: &'a Doc,
    /// Those that the module of the place knows.
    pub types: &'a Types,
    pub lines: &'a Lines,
    /// All that there are at the place.
    pub vars: &'a [Variable],
    pub rva: u32,
    /// Which of the functions that are inlined there, and its name.
    pub level: usize,
    pub function: &'a str,
}

/// What the places of a variable count from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum From {
    /// The start of the module that the place is in.
    Here,
    /// An address of the document.
    At(u64),
}

/// Something at an address, by a name that the user gave to it.
fn marked(doc: &Doc, m: &Mark) -> Option<(Variable, From)> {
    let size = doc.know.types.size_of(&m.ty) as u32;
    let part = Part { of: 0..size, at: Where::Static(0), maybe: false };
    let var = Variable { name: m.name.clone(), ty: m.ty.clone(), size, arg: false, level: 0, parts: vec![part], lost: false, refers: false };
    Some((var, From::At(doc.va(m.range.start)?)))
}

impl Words<'_> {
    /// What was typed, with the parts of `this` as such: they have their value there.
    pub fn read(&self, text: &str) -> Result<Say, String> {
        Ok(Say::parse(text).map_err(|m| m.text)?.spelled(&|name| self.way(name)))
    }

    /// The names on the way to something that is found in `this`, or in the one a lambda has captured.
    fn way(&self, name: &str) -> Option<Vec<String>> {
        let (var, way) = self.lines.meant(self.types, self.rva, self.level, name).filter(|_| !name.contains("::"))?;
        // What is in a base class is found there by its own name.
        let parts = way.split("->").skip(1).filter_map(|p| p.rsplit('.').next());
        (!way.is_empty()).then(|| [&*var.name].into_iter().chain(parts).map(String::from).collect())
    }

    /// The variable of a name, and what its place counts from. An error says why nobody can tell.
    pub fn find(&self, name: &str) -> Known<(Variable, From)> {
        let of = |at: &dyn Fn(usize) -> bool| self.vars.iter().find(|v| v.name == name && at(v.level));
        // An outer function is still running, and a question may be about it. One that is about to begin
        // is asked last.
        match of(&|l| l == self.level).or_else(|| of(&|l| l > self.level)).or_else(|| of(&|_| true)) {
            Some(v) => Ok(Some((v.clone(), From::Here))),
            None => self.outside(name),
        }
    }

    /// The same for one outside of functions: in the module of the place first.
    pub fn outside(&self, name: &str) -> Known<(Variable, From)> {
        if let Some(v) = self.lines.outside(self.rva, self.function, name)? {
            return Ok(Some((v, From::Here)));
        }
        if let Some(m) = self.doc.know.marks.all().iter().find(|m| m.origin == Origin::User && m.name == name) {
            return Ok(marked(self.doc, m));
        }
        let mut found = None;
        for (base, lines) in self.doc.lines.ready().filter(|m| !std::ptr::eq(m.1, self.lines)) {
            let Some(v) = lines.outside(u32::MAX, "", name)? else { continue };
            if found.replace((v, From::At(base))).is_some() {
                return Err(format!("Several modules have a variable '{name}'"));
            }
        }
        Ok(found)
    }
}
