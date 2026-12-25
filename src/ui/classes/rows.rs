//! What rows a class has. Only those that are seen are made.
use super::model::Key;
use crate::re::{
    source::amend::{At, Class},
    types::{Type, Types},
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub struct Tree<'a> {
    pub types: &'a Types,
    pub class: &'a dyn Fn(&str) -> Option<Arc<Class>>,
    pub open: &'a HashSet<Key>,
    pub more: &'a HashMap<Key, usize>,
    pub widths: &'a HashMap<Key, u8>,
}

/// What the rows are of.
#[derive(Clone, PartialEq, Debug)]
pub enum Root {
    /// An object of a class. Without an address only its fields are known.
    Class { name: Arc<str>, va: Option<u64> },
    /// So many bytes that nobody has said anything about.
    Raw { va: u64, size: u64 },
}

/// What a row shows, which says how it is drawn and what can be done with it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shown {
    Field,
    Unknown,
    Gap,
    Base,
    Table,
    /// A structure, a union or an array, with a summary.
    Group,
    Pointer,
    /// A pointer to a function.
    Call,
    Bits,
    /// This address and class are open above already.
    Again,
    /// So many more elements that are not shown.
    More(usize),
    /// The limits are reached.
    Full,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Row {
    pub key: Key,
    pub depth: u8,
    pub what: Shown,
    pub class: Arc<str>,
    pub at: At,
    pub offset: u32,
    pub va: Option<u64>,
    pub ty: Type,
    pub bits: Option<(u8, u8)>,
    pub name: Arc<str>,
    pub comment: Arc<str>,
    pub locked: Option<&'static str>,
    /// The pointer it was reached by, for raw rows below a `void *`.
    pub from: Option<(Arc<str>, At)>,
}

/// Blocks of rows with their counts, so that only what is seen is made.
#[derive(Default)]
pub struct Plan {
    rows: Vec<Row>,
}

/// What is kept of the rows from frame to frame.
#[derive(Default)]
pub struct Cache {}

pub fn plan(_t: &Tree, _root: Root, _read: &dyn Fn(u64, &mut [u8]) -> bool) -> Plan {
    Plan::default()
}

impl Plan {
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn row(&self, i: usize) -> Row {
        self.rows[i].clone()
    }
    pub fn find(&self, k: &Key) -> Option<usize> {
        self.rows.iter().position(|r| r.key == *k)
    }
}
