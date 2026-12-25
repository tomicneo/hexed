//! What the texts of functions say beyond what is known, for the listing and all that reads from it.
//! It is asked last, and shown as what it is: a guess.
use super::{Flow, Kind, Means, Pseudo, Storage};
use std::collections::HashMap;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Guesses {
    by_function: HashMap<u64, Of>,
    /// Goes up with each change.
    pub turn: u64,
}

#[derive(Clone, Default, PartialEq, Debug)]
struct Of {
    /// By offset from the stack pointer at the entry: name and type.
    slots: HashMap<i32, (String, String)>,
    /// By instruction: a type, and where in it the instruction reads or writes.
    fields: HashMap<u64, (String, u32)>,
    /// The first lines of the text, without a name that is no more than an address.
    proto: Option<String>,
}

impl Guesses {
    /// Take in the text of a function, or drop what the one before said. Returns whether that is news.
    pub fn learn(&mut self, function: u64, p: Option<(&Pseudo, &Flow)>) -> bool {
        let new = p.map(|(p, flow)| Of::new(function, p, flow));
        if self.by_function.get(&function) == new.as_ref() {
            return false;
        }
        match new {
            Some(new) => drop(self.by_function.insert(function, new)),
            None => drop(self.by_function.remove(&function)),
        }
        self.turn += 1;
        true
    }

    pub fn slot(&self, function: u64, at: i32) -> Option<(&str, &str)> {
        self.by_function.get(&function)?.slots.get(&at).map(|s| (&*s.0, &*s.1))
    }

    /// `disp` is what the instruction adds to a register.
    pub fn field(&self, function: u64, ip: u64, disp: i64) -> Option<(&str, u32)> {
        self.by_function.get(&function)?.fields.get(&ip).filter(|f| f.1 as i64 == disp).map(|f| (&*f.0, f.1))
    }

    /// What a function seems to take and return, in C.
    pub fn proto(&self, function: u64) -> Option<&str> {
        self.by_function.get(&function)?.proto.as_deref()
    }

    /// Whether anything is known of the stack of a function.
    pub fn has_slots(&self, function: u64) -> bool {
        self.by_function.get(&function).is_some_and(|f| !f.slots.is_empty())
    }
}

impl Of {
    fn new(function: u64, p: &Pseudo, flow: &Flow) -> Self {
        let telling = |n: &str| !["Var", "Stack_", "param_", "local_", "in_", "extraout"].iter().any(|s| n.contains(s));
        let slots = p.variables.iter().enumerate().filter(|v| telling(&v.1.name)).filter_map(|(n, v)| match v.storage {
            Some(Storage::Stack(at)) => Some((at, (v.name.clone(), v.ty.clone()))),
            _ => Some((flow.put_away(n as u32)?, (v.name.clone(), v.ty.clone()))),
        }).collect();
        let mut fields: HashMap<u64, (String, u32)> = HashMap::new();
        // `a->b.c` is two marks for one instruction, the outer one first.
        for m in &p.marks {
            if let (Some(at), Means::Field(ty, by)) = (m.at, &m.means) {
                fields.entry(at).and_modify(|f| f.1 += by).or_insert_with(|| (ty.clone(), *by));
            }
        }
        for (at, ty, by) in &p.fields {
            fields.insert(*at, (ty.clone(), *by));
        }
        let head = p.marks.iter().find(|m| m.kind == Kind::Function && m.means == Means::Function(function));
        let proto = head.and_then(|m| {
            let from = p.text[..m.range.start as usize].rfind("*/\n").map_or(0, |i| i + 3);
            let to = p.text[from..].find("\n{")? + from;
            Some(p.text[from..to].split_whitespace().collect::<Vec<_>>().join(" "))
        });
        Self { slots, fields, proto }
    }
}
