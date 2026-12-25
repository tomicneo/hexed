//! A value of the program, opened as far as the user has opened it: the rows of a card and of Variables.
use crate::re::{
    source::holds::{Holds, Row, Thing},
    types::{Prim, Type},
};
use std::collections::{HashMap, HashSet};

/// Rows of one value that are listed until more are asked for.
const MANY: usize = 1000;
/// Nobody reads through more than these, and all of them are read again at every stop.
const ALL: usize = 10_000;

/// What the user has opened and closed.
#[derive(Clone, Default, PartialEq, Debug)]
pub(in crate::ui) struct Open {
    /// Those that are not as they were at first.
    flipped: HashSet<String>,
    more: HashMap<String, usize>,
}

impl Open {
    pub fn flip(&mut self, key: &str) {
        if !self.flipped.remove(key) {
            self.flipped.insert(key.into());
        }
    }
    pub fn more(&mut self, key: &str) {
        *self.more.entry(key.into()).or_default() += MANY;
    }
}

#[derive(Clone, PartialEq, Debug)]
pub(in crate::ui) struct Line {
    pub depth: usize,
    /// The way here from the top, for `Open`.
    pub key: String,
    pub name: String,
    /// How the program's words lead here, if they do.
    pub say: Option<String>,
    pub thing: Thing,
    /// The short form, if it has one.
    pub text: Option<String>,
    pub opens: bool,
    pub open: bool,
    /// Not a value: so many rows of the one named by `key` are left.
    pub left: u64,
}

impl Line {
    /// A name without a value.
    pub fn empty(name: &str) -> Self {
        let thing = Thing { ty: Type::Prim(Prim::Void), bytes: vec![], at: None, bits: None };
        Self { depth: 0, key: name.into(), name: name.into(), say: None, thing, text: None, opens: false, open: false, left: 0 }
    }

    /// The row that has the fields of a container as they lie in memory.
    pub fn stored(&self) -> bool {
        self.key.ends_with("/stored")
    }
}

/// What a value is called where it stands.
pub(in crate::ui) struct Root {
    pub key: String,
    pub name: String,
    pub say: Option<String>,
    pub thing: Thing,
    /// Open until the user closes it.
    pub open: bool,
}

/// List a value and what is open in it.
pub(in crate::ui) fn grow(h: &Holds, root: Root, open: &Open, rust: bool, out: &mut Vec<Line>) {
    Growing { h, open, rust, out }.add(root, 0);
}

struct Growing<'a, 'h> {
    h: &'a Holds<'h>,
    open: &'a Open,
    rust: bool,
    out: &'a mut Vec<Line>,
}

impl Growing<'_, '_> {
    fn add(&mut self, r: Root, depth: usize) {
        if self.out.len() >= ALL {
            return;
        }
        let first = self.h.rows(&r.thing, 0, 1);
        let kept = self.kept(&r.thing);
        let opens = !first.list.is_empty() || kept.is_some();
        let is_open = opens && r.open != self.open.flipped.contains(&r.key);
        let Root { key, name, say, thing, .. } = r;
        let text = self.h.line(&thing);
        self.out.push(Line { depth, key: key.clone(), name, say: say.clone(), thing: thing.clone(), text, opens, open: is_open, left: 0 });
        if !is_open || depth > 60 {
            return;
        }
        let many = MANY + self.open.more.get(&key).copied().unwrap_or_default();
        let rows = self.h.rows(&thing, 0, many);
        let left = rows.count.saturating_sub(rows.list.len() as u64);
        self.children(&key, say.as_deref(), &thing, rows.list, depth + 1);
        // Broken lists end before all that they are said to have.
        if left > 0 && rows.count > many as u64 {
            self.out.push(Line { depth: depth + 1, key: key.clone(), name: String::new(), say: None, thing: thing.clone(), text: None, opens: false, open: false, left });
        }
        if let Some(kept) = kept {
            let inner = format!("{key}/stored");
            let is_open = self.open.flipped.contains(&inner);
            self.out.push(Line { depth: depth + 1, key: inner.clone(), name: "as it is stored".into(), say: None, thing: kept.clone(), text: None, opens: true, open: is_open, left: 0 });
            if is_open {
                self.children(&inner, say.as_deref(), &kept, self.h.stored(&kept), depth + 2);
            }
        }
    }

    /// The container with fields of its own that a value is, or leads to.
    fn kept(&self, t: &Thing) -> Option<Thing> {
        let mut t = t.clone();
        for _ in 0..8 {
            if !matches!(self.h.types.strip(&t.ty), Type::Pointer(_)) {
                break;
            }
            t = self.h.inside(&t)?;
        }
        (self.h.contains(&t) && !self.h.stored(&t).is_empty()).then_some(t)
    }

    fn children(&mut self, key: &str, say: Option<&str>, of: &Thing, rows: Vec<Row>, depth: usize) {
        let arrow = !self.rust && self.h.pointer(of).is_some();
        // Elements of what a pointer leads to, and not those that lie where it points.
        let (list, led) = match self.h.types.strip(&of.ty) {
            Type::Pointer(_) => (self.h.inside(of), true),
            _ => (Some(of.clone()), false),
        };
        // Those of a pair have no number in the program.
        let list = say.filter(|_| list.is_some_and(|t| self.h.count(&t).is_some())).map(|s| if led { format!("(*{s})") } else { s.into() });
        for (i, r) in rows.into_iter().enumerate() {
            let say = if r.name.starts_with('[') { list.as_ref().map(|l| format!("{l}{}", r.name)) } else { say.and_then(|s| way(s, arrow, &r)) };
            self.add(Root { key: format!("{key}/{i}:{}", r.name), name: r.name, say, thing: r.thing, open: false }, depth);
        }
    }
}

/// The program's words for a part of what `say` means.
fn way(say: &str, arrow: bool, r: &Row) -> Option<String> {
    // What a base has is found without its name, which is that of its type.
    if matches!(&r.thing.ty, Type::Named(n) if n.ends_with(&*r.name)) {
        return Some(say.into());
    }
    let name = &r.name;
    let plain = !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$');
    plain.then(|| format!("{say}{}{name}", if arrow { "->" } else { "." }))
}
